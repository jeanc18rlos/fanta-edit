mod event_coalescer;
mod posthog;

use crate::TelemetrySettings;
use anyhow::{Context as _, Result};
use clock::SystemClock;
use fs::Fs;
use futures::channel::mpsc;
use futures::{Future, StreamExt};
use gpui::{App, AppContext as _, BackgroundExecutor, BorrowAppContext as _, Task};
use http_client::HttpClientWithUrl;
use parking_lot::Mutex;
use regex::Regex;
use release_channel::ReleaseChannel;
use settings::{Settings, SettingsStore};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::sync::LazyLock;
use std::time::Instant;
use std::{env, mem, path::PathBuf, sync::Arc, time::Duration};
use telemetry_events::{AssistantEventData, AssistantPhase, Event, EventRequestBody, EventWrapper};

pub struct TelemetrySubscription {
    pub historical_events: Result<HistoricalEvents>,
    pub queued_events: Vec<EventWrapper>,
    pub live_events: mpsc::UnboundedReceiver<EventWrapper>,
}

pub struct HistoricalEvents {
    pub events: Vec<EventWrapper>,
    pub parse_error_count: usize,
}
use util::ResultExt as _;
use worktree::{UpdatedEntriesSet, WorktreeId};

use self::event_coalescer::EventCoalescer;
use self::posthog::PostHog;

pub struct Telemetry {
    clock: Arc<dyn SystemClock>,
    http_client: Arc<HttpClientWithUrl>,
    executor: BackgroundExecutor,
    state: Arc<Mutex<TelemetryState>>,
    posthog: Option<PostHog>,
    posthog_flags_task: Mutex<Option<Task<()>>>,
}

struct TelemetryState {
    settings: TelemetrySettings,
    system_id: Option<Arc<str>>,       // Per system
    installation_id: Option<Arc<str>>, // Per app installation (different for dev, nightly, preview, and stable)
    session_id: Option<String>,        // Per app launch
    metrics_id: Option<Arc<str>>,      // Per logged-in user
    plan: Option<&'static str>,
    organization_id: Option<Arc<str>>,
    release_channel: Option<ReleaseChannel>,
    architecture: &'static str,
    events_queue: Vec<EventWrapper>,
    flush_events_task: Option<Task<()>>,

    log_file: Option<File>,
    is_staff: Option<bool>,
    first_event_date_time: Option<Instant>,
    first_event_timestamp: Option<chrono::DateTime<chrono::Utc>>,
    posthog_session: Option<PostHogSession>,
    posthog_flags: HashMap<String, serde_json::Value>,
    current_screen: &'static str,
    underlying_screen: &'static str,
    event_coalescer: EventCoalescer,
    max_queue_size: usize,
    worktrees_with_project_type_events_sent: HashSet<WorktreeId>,

    os_name: String,
    app_version: String,
    os_version: Option<String>,

    subscribers: Vec<mpsc::UnboundedSender<EventWrapper>>,
}

struct PostHogSession {
    id: String,
    started_at: Instant,
    last_event_at: Instant,
}

#[cfg(debug_assertions)]
const MAX_QUEUE_LEN: usize = 5;

#[cfg(not(debug_assertions))]
const MAX_QUEUE_LEN: usize = 50;

#[cfg(debug_assertions)]
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

#[cfg(not(debug_assertions))]
const FLUSH_INTERVAL: Duration = Duration::from_secs(60 * 5);
const POSTHOG_FLUSH_INTERVAL: Duration = Duration::from_secs(30);
const POSTHOG_FLAGS_INTERVAL: Duration = Duration::from_secs(60);
const POSTHOG_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const POSTHOG_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const POSTHOG_SESSION_MAX_DURATION: Duration = Duration::from_secs(24 * 60 * 60);
static FANTA_CLIENT_CHECKSUM_SEED: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
    option_env!("FANTA_CLIENT_CHECKSUM_SEED")
        .map(|s| s.as_bytes().into())
        .or_else(|| {
            env::var("FANTA_CLIENT_CHECKSUM_SEED")
                .ok()
                .map(|s| s.as_bytes().into())
        })
});

pub static MINIDUMP_ENDPOINT: LazyLock<Option<String>> = LazyLock::new(|| {
    option_env!("FANTA_MINIDUMP_ENDPOINT")
        .map(str::to_string)
        .or_else(|| env::var("FANTA_MINIDUMP_ENDPOINT").ok())
});

static DOTNET_PROJECT_FILES_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(global\.json|Directory\.Build\.props|.*\.(csproj|fsproj|vbproj|sln))$").unwrap()
});

pub fn os_name() -> String {
    #[cfg(target_os = "macos")]
    {
        "macOS".to_string()
    }
    #[cfg(target_os = "linux")]
    {
        format!("Linux {}", gpui::guess_compositor())
    }
    #[cfg(target_os = "freebsd")]
    {
        format!("FreeBSD {}", gpui::guess_compositor())
    }

    #[cfg(target_os = "windows")]
    {
        "Windows".to_string()
    }
}

/// Note: This might do blocking IO! Only call from background threads
pub fn os_version() -> String {
    cfg_select! {
       feature = "test-support" => {
           // MacOS branch in particular is quite slow, hence we ought to "avoid" it in tests.
           "test binary".to_owned()
       }
       target_os = "macos" => {
           static MACOS_VERSION_REGEX: LazyLock<Regex> = LazyLock::new(|| {
               Regex::new(r"(\s*\(Build [^)]*[0-9]\))").unwrap()
           });
           use objc2_foundation::NSProcessInfo;
           let process_info = NSProcessInfo::processInfo();
           let version_nsstring = process_info.operatingSystemVersionString();
           // "Version 15.6.1 (Build 24G90)" -> "15.6.1 (Build 24G90)"
           let version_string = version_nsstring.to_string().replace("Version ", "");
           // "15.6.1 (Build 24G90)" -> "15.6.1"
           // "26.0.0 (Build 25A5349a)" -> unchanged (Beta or Rapid Security Response; ends with letter)
           MACOS_VERSION_REGEX
               .replace_all(&version_string, "")
               .to_string()
       }
       any(target_os = "linux", target_os = "freebsd") => {
           use std::path::Path;

           let content = if let Ok(file) = std::fs::read_to_string(&Path::new("/etc/os-release")) {
               file
           } else if let Ok(file) = std::fs::read_to_string(&Path::new("/usr/lib/os-release")) {
               file
           } else if let Ok(file) = std::fs::read_to_string(&Path::new("/var/run/os-release")) {
               file
           } else {
               log::error!(
                   "Failed to load /etc/os-release, /usr/lib/os-release, or /var/run/os-release"
               );
               "".to_string()
           };
           util::parse_os_release(&content).unwrap_or_else(|| "unknown".to_string())
       }
       target_os = "windows" => {
           let mut info = unsafe { std::mem::zeroed() };
           let status = unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut info) };
           if status.is_ok() {
               semver::Version::new(
                   info.dwMajorVersion as _,
                   info.dwMinorVersion as _,
                   info.dwBuildNumber as _,
               )
               .to_string()
           } else {
               "unknown".to_string()
           }
       }
    }
}

impl Telemetry {
    pub fn new(
        clock: Arc<dyn SystemClock>,
        client: Arc<HttpClientWithUrl>,
        cx: &mut App,
    ) -> Arc<Self> {
        let posthog = match PostHog::from_env() {
            Ok(posthog) => posthog,
            Err(error) => {
                log::error!("PostHog configuration is invalid: {error:#}");
                None
            }
        };
        Self::new_with_posthog(clock, client, posthog, cx)
    }

    fn new_with_posthog(
        clock: Arc<dyn SystemClock>,
        client: Arc<HttpClientWithUrl>,
        posthog: Option<PostHog>,
        cx: &mut App,
    ) -> Arc<Self> {
        let state = Arc::new(Mutex::new(TelemetryState {
            settings: *TelemetrySettings::get_global(cx),
            architecture: env::consts::ARCH,
            release_channel: ReleaseChannel::try_global(cx),
            system_id: None,
            installation_id: None,
            session_id: None,
            metrics_id: None,
            plan: None,
            organization_id: None,
            events_queue: Vec::new(),
            flush_events_task: None,
            log_file: None,
            is_staff: None,
            first_event_date_time: None,
            first_event_timestamp: None,
            posthog_session: None,
            posthog_flags: HashMap::new(),
            current_screen: "launch",
            underlying_screen: "workspace.canvas",
            event_coalescer: EventCoalescer::new(clock.clone()),
            max_queue_size: MAX_QUEUE_LEN,
            worktrees_with_project_type_events_sent: HashSet::new(),

            os_version: None,
            os_name: os_name(),
            app_version: release_channel::AppVersion::global(cx).to_string(),
            subscribers: Vec::new(),
        }));

        cx.background_spawn({
            let state = state.clone();
            let os_version = os_version();
            state.lock().os_version = Some(os_version);
            async move {
                if let Some(tempfile) = File::create(Self::log_file_path()).ok() {
                    state.lock().log_file = Some(tempfile);
                }
            }
        })
        .detach();

        cx.observe_global::<SettingsStore>({
            let state = state.clone();

            move |cx| {
                let mut state = state.lock();
                state.settings = *TelemetrySettings::get_global(cx);
                if !state.settings.metrics {
                    state.events_queue.clear();
                    state.first_event_date_time = None;
                    state.first_event_timestamp = None;
                    state.posthog_session = None;
                    state.posthog_flags.clear();
                    state.current_screen = "launch";
                    state.underlying_screen = "workspace.canvas";
                    state.flush_events_task.take();
                }
            }
        })
        .detach();

        let this = Arc::new(Self {
            clock,
            http_client: client,
            executor: cx.background_executor().clone(),
            state,
            posthog,
            posthog_flags_task: Mutex::new(None),
        });

        let (tx, mut rx) = mpsc::unbounded();
        if !cfg!(any(test, feature = "test-support")) {
            ::telemetry::init(tx);
        }

        cx.background_spawn({
            let this = Arc::downgrade(&this);
            async move {
                if cfg!(feature = "test-support") {
                    return;
                }
                while let Some(event) = rx.next().await {
                    let Some(state) = this.upgrade() else { break };
                    state.report_event(Event::Flexible(event))
                }
            }
        })
        .detach();

        // We should only ever have one instance of Telemetry, leak the subscription to keep it alive
        // rather than store in TelemetryState, complicating spawn as subscriptions are not Send
        std::mem::forget(cx.on_app_quit({
            let this = this.clone();
            move |_| this.shutdown_telemetry()
        }));

        this
    }

    #[cfg(any(test, feature = "test-support"))]
    fn shutdown_telemetry(self: &Arc<Self>) -> impl Future<Output = ()> + use<> {
        Task::ready(())
    }

    // Skip calling this function in tests.
    // TestAppContext ends up calling this function on shutdown and it panics when trying to find the TelemetrySettings
    #[cfg(not(any(test, feature = "test-support")))]
    fn shutdown_telemetry(self: &Arc<Self>) -> impl Future<Output = ()> + use<> {
        self.report_event(Event::Flexible(telemetry::Event {
            event_type: "App Closed".into(),
            event_properties: Default::default(),
        }));
        self.flush_events()
    }

    pub fn log_file_path() -> PathBuf {
        paths::logs_dir().join("telemetry.log")
    }

    pub async fn subscribe_with_history(
        self: &Arc<Self>,
        fs: Arc<dyn Fs>,
    ) -> TelemetrySubscription {
        let historical_events = self.read_log_file(fs).await;

        let mut state = self.state.lock();
        let queued_events: Vec<EventWrapper> = state.events_queue.clone();

        let (tx, rx) = mpsc::unbounded();
        state.subscribers.push(tx);

        drop(state);

        TelemetrySubscription {
            historical_events,
            queued_events,
            live_events: rx,
        }
    }

    async fn read_log_file(self: &Arc<Self>, fs: Arc<dyn Fs>) -> anyhow::Result<HistoricalEvents> {
        const MAX_LOG_READ: usize = 5 * 1024 * 1024;

        let path = Self::log_file_path();

        let content = fs
            .load_bytes(&path)
            .await
            .with_context(|| format!("failed to load telemetry log from {:?}", path))?;

        let start_offset = if content.len() > MAX_LOG_READ {
            let skip = content.len() - MAX_LOG_READ;
            content[skip..]
                .iter()
                .position(|&b| b == b'\n')
                .map(|pos| skip + pos + 1)
                .unwrap_or(skip)
        } else {
            0
        };

        let content_str = std::str::from_utf8(&content[start_offset..])
            .context("telemetry log file contains invalid UTF-8")?;

        let mut events = Vec::new();
        let mut parse_error_count = 0;

        for line in content_str.lines() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<EventWrapper>(line) {
                Ok(event) => events.push(event),
                Err(_) => parse_error_count += 1,
            }
        }

        Ok(HistoricalEvents {
            events,
            parse_error_count,
        })
    }

    pub fn has_checksum_seed(&self) -> bool {
        FANTA_CLIENT_CHECKSUM_SEED.is_some()
    }

    pub fn start(
        self: &Arc<Self>,
        system_id: Option<String>,
        installation_id: Option<String>,
        session_id: String,
        cx: &App,
    ) {
        let mut state = self.state.lock();
        state.system_id = system_id.map(|id| id.into());
        state.installation_id = installation_id.map(|id| id.into());
        state.session_id = Some(session_id);
        state.app_version = release_channel::AppVersion::global(cx).to_string();
        state.os_name = os_name();
    }

    pub fn start_posthog(self: &Arc<Self>, cx: &mut App) {
        if self.posthog.is_none() {
            return;
        }

        self.refresh_posthog_flags(cx);
        cx.observe_global::<SettingsStore>({
            let this = self.clone();
            let mut metrics_enabled = TelemetrySettings::get_global(cx).metrics;
            move |cx| {
                let next_metrics_enabled = TelemetrySettings::get_global(cx).metrics;
                if metrics_enabled != next_metrics_enabled {
                    metrics_enabled = next_metrics_enabled;
                    this.refresh_posthog_flags(cx);
                }
            }
        })
        .detach();
    }

    fn refresh_posthog_flags(self: &Arc<Self>, cx: &mut App) {
        self.posthog_flags_task.lock().take();
        self.state.lock().posthog_flags.clear();
        cx.update_default_global::<feature_flags::FeatureFlagStore, _>(|store, _| {
            store.clear_remote_flags();
        });

        if !TelemetrySettings::get_global(cx).metrics {
            return;
        }
        let Some(posthog) = self.posthog.clone() else {
            return;
        };
        let (Some(distinct_id), person_properties) = ({
            let state = self.state.lock();
            (
                state.installation_id.clone(),
                serde_json::json!({
                    "app_version": state.app_version,
                    "os": state.os_name,
                    "architecture": state.architecture,
                    "release_channel": state.release_channel.map(|channel| channel.display_name()),
                }),
            )
        }) else {
            return;
        };

        let http_client = self.http_client.clone();
        let executor = self.executor.clone();
        let state = self.state.clone();
        *self.posthog_flags_task.lock() = Some(cx.spawn(async move |cx| {
            loop {
                let result = executor
                    .spawn({
                        let posthog = posthog.clone();
                        let http_client = http_client.clone();
                        let distinct_id = distinct_id.clone();
                        let person_properties = person_properties.clone();
                        let executor = executor.clone();
                        async move {
                            with_posthog_timeout(
                                &executor,
                                posthog.fetch_flags(
                                    http_client.as_ref(),
                                    &distinct_id,
                                    person_properties,
                                ),
                            )
                            .await
                        }
                    })
                    .await;
                match result {
                    Ok(flags) => cx.update(|cx| {
                        if TelemetrySettings::get_global(cx).metrics {
                            state.lock().posthog_flags = flags.clone();
                            cx.update_default_global::<feature_flags::FeatureFlagStore, _>(
                                |store, _| store.update_remote_flags(flags),
                            );
                        }
                    }),
                    Err(error) => log::warn!("Failed to refresh PostHog feature flags: {error:#}"),
                }
                executor.timer(POSTHOG_FLAGS_INTERVAL).await;
            }
        }));
    }

    pub fn metrics_enabled(self: &Arc<Self>) -> bool {
        self.state.lock().settings.metrics
    }

    pub fn diagnostics_enabled(self: &Arc<Self>) -> bool {
        self.state.lock().settings.diagnostics
    }

    pub fn set_authenticated_user_info(
        self: &Arc<Self>,
        metrics_id: Option<String>,
        is_staff: bool,
    ) {
        let mut state = self.state.lock();

        if !state.settings.metrics {
            return;
        }

        let metrics_id: Option<Arc<str>> = metrics_id.map(|id| id.into());
        let signed_in_as_another_user = metrics_id.is_some() && state.metrics_id != metrics_id;
        state.metrics_id.clone_from(&metrics_id);
        state.is_staff = Some(is_staff);
        if metrics_id.is_none() {
            state.plan = None;
            state.organization_id = None;
        }
        drop(state);
        if signed_in_as_another_user {
            // Links this installation's earlier events to the account in PostHog.
            self.report_event(Event::Flexible(telemetry::Event {
                event_type: "$identify".into(),
                event_properties: Default::default(),
            }));
        }
    }

    /// The signed-in account's plan, as one of a fixed set of identifiers.
    pub fn set_plan(self: &Arc<Self>, plan: Option<&'static str>) {
        self.state.lock().plan = plan;
    }

    /// The signed-in account's active organization, which groups its events.
    pub fn set_organization_id(self: &Arc<Self>, organization_id: Option<Arc<str>>) {
        self.state.lock().organization_id = organization_id;
    }

    pub fn report_assistant_event(self: &Arc<Self>, event: AssistantEventData) {
        if event.phase == AssistantPhase::Response {
            let span_id = uuid::Uuid::now_v7().to_string();
            let mut properties = HashMap::from([
                (
                    "$ai_trace_id".into(),
                    event
                        .conversation_id
                        .clone()
                        .unwrap_or_else(|| span_id.clone())
                        .into(),
                ),
                ("$ai_span_id".into(), span_id.into()),
                ("$ai_span_name".into(), "inline_assistant".into()),
                ("$ai_model".into(), event.model.clone().into()),
                ("$ai_provider".into(), event.model_provider.clone().into()),
                ("$ai_is_error".into(), event.error_message.is_some().into()),
                (
                    "status".into(),
                    if event.error_message.is_some() {
                        "failed"
                    } else {
                        "succeeded"
                    }
                    .into(),
                ),
                ("source".into(), "inline_assistant".into()),
            ]);
            if let Some(latency) = event.response_latency {
                properties.insert("$ai_latency".into(), latency.as_secs_f64().into());
            }
            self.report_event(Event::Flexible(telemetry::Event {
                event_type: "$ai_generation".into(),
                event_properties: properties,
            }));
        }
        let event_type = match event.phase {
            AssistantPhase::Response => "Assistant Responded",
            AssistantPhase::Invoked => "Assistant Invoked",
            AssistantPhase::Accepted => "Assistant Response Accepted",
            AssistantPhase::Rejected => "Assistant Response Rejected",
        };

        telemetry::event!(
            event_type,
            conversation_id = event.conversation_id,
            kind = event.kind,
            phase = event.phase,
            message_id = event.message_id,
            model = event.model,
            model_provider = event.model_provider,
            response_latency = event.response_latency,
            error_message = event.error_message,
            language_name = event.language_name,
        );
    }

    pub fn log_edit_event(self: &Arc<Self>, environment: &'static str, is_via_ssh: bool) {
        static LAST_EVENT_TIME: Mutex<Option<Instant>> = Mutex::new(None);

        let mut state = self.state.lock();
        let period_data = state.event_coalescer.log_event(environment);
        drop(state);

        if let Some(mut last_event) = LAST_EVENT_TIME.try_lock() {
            let current_time = std::time::Instant::now();
            let last_time = last_event.get_or_insert(current_time);

            if current_time.duration_since(*last_time) > Duration::from_secs(60 * 10) {
                *last_time = current_time;
            } else {
                return;
            }

            if let Some((start, end, environment)) = period_data {
                let duration = end
                    .saturating_duration_since(start)
                    .min(Duration::from_secs(60 * 60 * 24))
                    .as_millis() as i64;

                telemetry::event!(
                    "Editor Edited",
                    duration = duration,
                    environment = environment,
                    is_via_ssh = is_via_ssh
                );
            }
        }
    }

    pub fn report_discovered_project_type_events(
        self: &Arc<Self>,
        worktree_id: WorktreeId,
        updated_entries_set: &UpdatedEntriesSet,
    ) {
        let Some(project_types) = self.detect_project_types(worktree_id, updated_entries_set)
        else {
            return;
        };

        for project_type in project_types {
            telemetry::event!("Project Opened", project_type = project_type);
        }
    }

    fn detect_project_types(
        self: &Arc<Self>,
        worktree_id: WorktreeId,
        updated_entries_set: &UpdatedEntriesSet,
    ) -> Option<Vec<String>> {
        let mut state = self.state.lock();

        if state
            .worktrees_with_project_type_events_sent
            .contains(&worktree_id)
        {
            return None;
        }

        let mut project_types: HashSet<&str> = HashSet::new();

        for (path, _, _) in updated_entries_set.iter() {
            let Some(file_name) = path.file_name() else {
                continue;
            };

            let project_type = match file_name {
                "pnpm-lock.yaml" => Some("pnpm"),
                "yarn.lock" => Some("yarn"),
                "package.json" => Some("node"),
                _ if DOTNET_PROJECT_FILES_REGEX.is_match(file_name) => Some("dotnet"),
                _ => None,
            };

            if let Some(project_type) = project_type {
                project_types.insert(project_type);
            };
        }

        if !project_types.is_empty() {
            state
                .worktrees_with_project_type_events_sent
                .insert(worktree_id);
        }

        let mut project_types: Vec<_> = project_types.into_iter().map(String::from).collect();
        project_types.sort();
        Some(project_types)
    }

    /// Report a telemetry event that originated on a remote server.
    ///
    /// The remote server cannot upload telemetry itself, so it forwards events
    /// (as a JSON-serialized [`Event`]) to the client. Since the OS metadata in
    /// [`EventRequestBody`] is batch-level (describing the uploading client),
    /// the remote server's OS is attached as event properties instead, so the
    /// origin can still be distinguished downstream.
    pub fn report_remote_event(
        self: &Arc<Self>,
        event_json: &str,
        connection_type: &str,
        os_name: String,
        os_version: Option<String>,
        architecture: String,
    ) -> Result<()> {
        // The remote server forwards a bare `telemetry_events::FlexibleEvent`
        // (the type behind `telemetry::event!`), not the tagged `Event` enum.
        let mut flexible: telemetry_events::FlexibleEvent =
            serde_json::from_str(event_json).context("invalid remote telemetry event")?;
        flexible
            .event_properties
            .insert("remote".into(), true.into());
        flexible
            .event_properties
            .insert("remote_connection_type".into(), connection_type.into());
        flexible
            .event_properties
            .insert("remote_os_name".into(), os_name.into());
        flexible
            .event_properties
            .insert("remote_architecture".into(), architecture.into());
        if let Some(os_version) = os_version {
            flexible
                .event_properties
                .insert("remote_os_version".into(), os_version.into());
        }
        self.report_event(Event::Flexible(flexible));
        Ok(())
    }

    /// Returns a snapshot of the currently queued (not-yet-flushed) telemetry
    /// events, for use in tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn queued_events(self: &Arc<Self>) -> Vec<telemetry_events::FlexibleEvent> {
        self.state
            .lock()
            .events_queue
            .iter()
            .map(|wrapper| {
                let Event::Flexible(event) = &wrapper.event;
                event.clone()
            })
            .collect()
    }

    fn report_event(self: &Arc<Self>, mut event: Event) {
        let mut state = self.state.lock();
        // RUST_LOG=telemetry=trace to debug telemetry events
        log::trace!(target: "telemetry", "{:?}", event);

        if !state.settings.metrics {
            return;
        }

        let date_time = self.clock.utc_now();
        let session_expired = state.posthog_session.as_ref().is_none_or(|session| {
            date_time.saturating_duration_since(session.last_event_at)
                >= POSTHOG_SESSION_IDLE_TIMEOUT
                || date_time.saturating_duration_since(session.started_at)
                    >= POSTHOG_SESSION_MAX_DURATION
        });
        if session_expired {
            state.posthog_session = Some(PostHogSession {
                id: uuid::Uuid::now_v7().to_string(),
                started_at: date_time,
                last_event_at: date_time,
            });
        }
        if let Some(session) = state.posthog_session.as_mut() {
            session.last_event_at = date_time;
            let Event::Flexible(event) = &mut event;
            event
                .event_properties
                .insert("$session_id".into(), session.id.clone().into());
        }
        let Event::Flexible(event_data) = &mut event;
        event_data
            .event_properties
            .insert("event_source".into(), "fanta".into());
        let valid_deduplication_id = matches!(
            event_data.event_type.as_str(),
            "$ai_generation" | "$ai_span"
        ) && event_data
            .event_properties
            .get("$insert_id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| uuid::Uuid::parse_str(value).is_ok());
        if !valid_deduplication_id {
            event_data
                .event_properties
                .insert("$insert_id".into(), uuid::Uuid::now_v7().to_string().into());
        }
        event_data.event_properties.remove("fanta_screen_changed");
        let screen = if event_data.event_type == "Fanta Settings Closed" {
            Some(state.underlying_screen)
        } else {
            posthog::screen_name(event_data)
        };
        if let Some(screen) = screen {
            if !screen.starts_with("settings.") && screen != "launch" {
                state.underlying_screen = screen;
            }
            if state.current_screen != screen || session_expired {
                state.current_screen = screen;
                event_data
                    .event_properties
                    .insert("fanta_screen_changed".into(), true.into());
            }
        }
        event_data
            .event_properties
            .insert("$screen_name".into(), state.current_screen.into());
        for account_property in ["plan", posthog::USER_ID, posthog::ORGANIZATION_ID] {
            event_data.event_properties.remove(account_property);
        }
        if let Some(plan) = state.plan {
            event_data
                .event_properties
                .insert("plan".into(), plan.into());
        }
        if let Some(user_id) = &state.metrics_id {
            event_data
                .event_properties
                .insert(posthog::USER_ID.into(), user_id.as_ref().into());
            if let Some(organization_id) = &state.organization_id {
                event_data.event_properties.insert(
                    posthog::ORGANIZATION_ID.into(),
                    organization_id.as_ref().into(),
                );
            }
        }
        event_data
            .event_properties
            .retain(|key, _| !key.starts_with("$feature/"));
        for (key, value) in &state.posthog_flags {
            if value.is_boolean() || value.is_string() {
                event_data
                    .event_properties
                    .insert(format!("$feature/{key}"), value.clone());
            }
        }

        if state.flush_events_task.is_none() {
            let this = self.clone();
            state.flush_events_task = Some(self.executor.spawn(async move {
                let interval = if this.posthog.is_some() {
                    POSTHOG_FLUSH_INTERVAL.min(FLUSH_INTERVAL)
                } else {
                    FLUSH_INTERVAL
                };
                this.executor.timer(interval).await;
                this.flush_events().detach();
            }));
        }

        let milliseconds_since_first_event = match state.first_event_date_time {
            Some(first_event_date_time) => date_time
                .saturating_duration_since(first_event_date_time)
                .min(Duration::from_secs(60 * 60 * 24))
                .as_millis() as i64,
            None => {
                state.first_event_date_time = Some(date_time);
                state.first_event_timestamp = Some(chrono::Utc::now());
                0
            }
        };

        let signed_in = state.metrics_id.is_some();
        let event_wrapper = EventWrapper {
            signed_in,
            milliseconds_since_first_event,
            event,
        };

        state
            .subscribers
            .retain(|tx| tx.unbounded_send(event_wrapper.clone()).is_ok());

        state.events_queue.push(event_wrapper);

        if state.installation_id.is_some() && state.events_queue.len() >= state.max_queue_size {
            drop(state);
            self.flush_events().detach();
        }
    }

    pub fn metrics_id(self: &Arc<Self>) -> Option<Arc<str>> {
        self.state.lock().metrics_id.clone()
    }

    pub fn system_id(self: &Arc<Self>) -> Option<Arc<str>> {
        self.state.lock().system_id.clone()
    }

    pub fn installation_id(self: &Arc<Self>) -> Option<Arc<str>> {
        self.state.lock().installation_id.clone()
    }

    pub fn is_staff(self: &Arc<Self>) -> Option<bool> {
        self.state.lock().is_staff
    }

    pub async fn flush_events_inner(self: &Arc<Self>) -> Result<()> {
        let (request_body, first_event_timestamp) = {
            let mut state = self.state.lock();
            state.first_event_date_time = None;
            let first_event_timestamp = state
                .first_event_timestamp
                .take()
                .unwrap_or_else(chrono::Utc::now);
            let events = mem::take(&mut state.events_queue);
            state.flush_events_task.take();
            if !state.settings.metrics || events.is_empty() {
                return Ok(());
            }

            let mut json_bytes = Vec::new();

            if let Some(file) = &mut state.log_file {
                for event in &events {
                    json_bytes.clear();
                    serde_json::to_writer(&mut json_bytes, event)?;
                    file.write_all(&json_bytes)?;
                    file.write_all(b"\n")?;
                }
            }

            (
                EventRequestBody {
                    system_id: state.system_id.as_deref().map(Into::into),
                    installation_id: state.installation_id.as_deref().map(Into::into),
                    session_id: state.session_id.clone(),
                    metrics_id: state.metrics_id.as_deref().map(Into::into),
                    is_staff: state.is_staff,
                    app_version: state.app_version.clone(),
                    os_name: state.os_name.clone(),
                    os_version: state.os_version.clone(),
                    architecture: state.architecture.to_string(),

                    release_channel: state
                        .release_channel
                        .map(|channel| channel.display_name().to_owned()),
                    events,
                },
                first_event_timestamp,
            )
        };

        if let Some(posthog) = &self.posthog {
            return with_posthog_timeout(&self.executor, async {
                for attempt in 0..3 {
                    if !self.metrics_enabled() {
                        return Ok(());
                    }
                    match posthog
                        .capture(
                            self.http_client.as_ref(),
                            &request_body,
                            first_event_timestamp,
                        )
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(error) if attempt < 2 => {
                            log::warn!("PostHog delivery failed; retrying: {error:#}");
                            self.executor.timer(Duration::from_secs(attempt + 1)).await;
                        }
                        Err(error) => return Err(error),
                    }
                }
                Ok(())
            })
            .await;
        }

        anyhow::Ok(())
    }

    pub fn flush_events(self: &Arc<Self>) -> Task<()> {
        let this = self.clone();
        self.executor.spawn(async move {
            this.flush_events_inner().await.log_err();
        })
    }
}

async fn with_posthog_timeout<T>(
    executor: &BackgroundExecutor,
    request: impl Future<Output = Result<T>>,
) -> Result<T> {
    let timeout = executor.timer(POSTHOG_REQUEST_TIMEOUT);
    futures::pin_mut!(request);
    match futures::future::select(request, timeout).await {
        futures::future::Either::Left((result, _)) => result,
        futures::future::Either::Right(_) => anyhow::bail!("PostHog request timed out"),
    }
}

pub fn calculate_json_checksum(json: &impl AsRef<[u8]>) -> Option<String> {
    let checksum_seed = FANTA_CLIENT_CHECKSUM_SEED.as_ref()?;

    let mut summer = Sha256::new();
    summer.update(checksum_seed);
    summer.update(json);
    summer.update(checksum_seed);
    let mut checksum = String::new();
    for byte in summer.finalize().as_slice() {
        use std::fmt::Write;
        write!(&mut checksum, "{:02x}", byte).unwrap();
    }

    Some(checksum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clock::FakeSystemClock;

    use gpui::TestAppContext;
    use http_client::FakeHttpClient;
    use std::collections::HashMap;
    use telemetry_events::FlexibleEvent;
    use util::rel_path::RelPath;
    use worktree::{PathChange, ProjectEntryId, WorktreeId};

    #[gpui::test]
    fn test_account_state_snapshots_at_capture_and_clears_on_sign_out(cx: &mut TestAppContext) {
        init_test(cx);
        let telemetry = cx.update(|cx| {
            let telemetry = Telemetry::new_with_posthog(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                None,
                cx,
            );
            telemetry.state.lock().max_queue_size = 100;
            telemetry
        });
        let report = || {
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: "Fanta Upgrade Prompt".into(),
                event_properties: HashMap::from([
                    ("reason".into(), "no_credits".into()),
                    ("plan".into(), "private plan text".into()),
                    (posthog::USER_ID.into(), "forged-user-id".into()),
                ]),
            }))
        };
        report();
        telemetry.set_authenticated_user_info(Some("user-id".into()), false);
        telemetry.set_plan(Some("pro"));
        telemetry.set_organization_id(Some("organization-id".into()));
        // Account refreshes repeat the same user and must not identify again.
        telemetry.set_authenticated_user_info(Some("user-id".into()), false);
        report();
        telemetry.set_authenticated_user_info(None, false);
        report();

        let state = telemetry.state.lock();
        let account_state = state
            .events_queue
            .iter()
            .map(|wrapper| {
                let Event::Flexible(event) = &wrapper.event;
                let property = |key: &str| {
                    event
                        .event_properties
                        .get(key)
                        .and_then(|value| value.as_str())
                };
                (
                    event.event_type.as_str(),
                    wrapper.signed_in,
                    property("plan"),
                    property(posthog::USER_ID),
                    property(posthog::ORGANIZATION_ID),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            account_state,
            [
                ("Fanta Upgrade Prompt", false, None, None, None),
                ("$identify", true, None, Some("user-id"), None),
                (
                    "Fanta Upgrade Prompt",
                    true,
                    Some("pro"),
                    Some("user-id"),
                    Some("organization-id")
                ),
                ("Fanta Upgrade Prompt", false, None, None, None),
            ]
        );
    }

    #[gpui::test]
    fn test_posthog_sessions_rotate_and_flags_snapshot_at_capture(cx: &mut TestAppContext) {
        init_test(cx);
        let clock = Arc::new(FakeSystemClock::new());
        let telemetry = cx.update(|cx| {
            let telemetry = Telemetry::new_with_posthog(
                clock.clone(),
                FakeHttpClient::with_200_response(),
                None,
                cx,
            );
            telemetry.state.lock().max_queue_size = 100;
            telemetry
        });
        let report = || {
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: "Fanta Action Invoked".into(),
                event_properties: HashMap::from([(
                    "action".into(),
                    "toolbar.tool.Rectangle".into(),
                )]),
            }))
        };
        telemetry
            .state
            .lock()
            .posthog_flags
            .insert("experiment".into(), "control".into());
        report();
        let first_session = telemetry
            .state
            .lock()
            .posthog_session
            .as_ref()
            .map(|session| session.id.clone());
        assert!(
            first_session.as_ref().is_some_and(
                |id| uuid::Uuid::parse_str(id).is_ok_and(|id| id.get_version_num() == 7)
            )
        );
        clock.advance(Duration::from_secs(29 * 60));
        telemetry
            .state
            .lock()
            .posthog_flags
            .insert("experiment".into(), "treatment".into());
        report();
        assert_eq!(
            telemetry
                .state
                .lock()
                .posthog_session
                .as_ref()
                .map(|session| session.id.clone()),
            first_session
        );
        let events = telemetry.queued_events();
        assert_eq!(
            events
                .first()
                .and_then(|event| event.event_properties.get("$feature/experiment")),
            Some(&serde_json::json!("control"))
        );
        assert_eq!(
            events
                .get(1)
                .and_then(|event| event.event_properties.get("$feature/experiment")),
            Some(&serde_json::json!("treatment"))
        );
        clock.advance(POSTHOG_SESSION_IDLE_TIMEOUT);
        report();
        let second_session = telemetry
            .state
            .lock()
            .posthog_session
            .as_ref()
            .map(|session| session.id.clone());
        assert_ne!(first_session, second_session);
        if let Some(session) = telemetry.state.lock().posthog_session.as_mut() {
            session.started_at = clock.utc_now() - POSTHOG_SESSION_MAX_DURATION;
        }
        report();
        assert_ne!(
            telemetry
                .state
                .lock()
                .posthog_session
                .as_ref()
                .map(|session| session.id.clone()),
            second_session
        );
    }

    #[gpui::test]
    fn test_posthog_settings_close_restores_native_screen(cx: &mut TestAppContext) {
        init_test(cx);
        let telemetry = cx.update(|cx| {
            Telemetry::new_with_posthog(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                None,
                cx,
            )
        });
        for (event_type, properties, expected) in [
            (
                "Fanta Action Invoked",
                HashMap::from([("action".into(), "editor.mode.Motion".into())]),
                "editor.motion",
            ),
            (
                "Fanta Settings Viewed",
                HashMap::from([("page".into(), "billing".into())]),
                "settings.billing",
            ),
            ("Fanta Settings Closed", HashMap::new(), "editor.motion"),
        ] {
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: event_type.into(),
                event_properties: properties,
            }));
            assert_eq!(telemetry.state.lock().current_screen, expected);
        }
    }

    #[gpui::test]
    async fn test_posthog_retries_preserve_event_identity(
        executor: BackgroundExecutor,
        cx: &mut TestAppContext,
    ) {
        use futures::AsyncReadExt as _;
        init_test(cx);
        let bodies = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
        let http = FakeHttpClient::create({
            let bodies = bodies.clone();
            move |mut request| {
                let bodies = bodies.clone();
                async move {
                    let mut body = Vec::new();
                    request.body_mut().read_to_end(&mut body).await?;
                    let body = serde_json::from_slice(&body)?;
                    let mut bodies = bodies.lock();
                    bodies.push(body);
                    Ok(http_client::Response::builder()
                        .status(if bodies.len() < 3 { 503 } else { 200 })
                        .body("{}".into())?)
                }
            }
        });
        let telemetry = cx.update(|cx| {
            let posthog = PostHog::for_test("phc_test", "https://analytics.example.com").log_err();
            assert!(posthog.is_some());
            let telemetry =
                Telemetry::new_with_posthog(Arc::new(FakeSystemClock::new()), http, posthog, cx);
            telemetry.start(
                None,
                Some("installation".into()),
                "legacy-session".into(),
                cx,
            );
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: "App Opened".into(),
                event_properties: HashMap::new(),
            }));
            telemetry
        });
        let task = telemetry.flush_events();
        cx.run_until_parked();
        assert_eq!(bodies.lock().len(), 1);
        executor.advance_clock(Duration::from_secs(1));
        assert_eq!(bodies.lock().len(), 2);
        executor.advance_clock(Duration::from_secs(2));
        task.await;
        let bodies = bodies.lock();
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies.first(), bodies.get(1));
        assert_eq!(bodies.first(), bodies.get(2));
    }

    #[gpui::test]
    async fn test_posthog_respects_consent_and_routes_requests(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        init_test(cx);
        let requests = Arc::new(AtomicUsize::new(0));
        let http = FakeHttpClient::create({
            let requests = requests.clone();
            move |request| {
                requests.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert_eq!(request.uri().host(), Some("analytics.example.com"));
                    let body = match request.uri().path() {
                        "/flags" => r#"{"flags":{},"errorsWhileComputingFlags":false}"#,
                        "/batch/" => "{}",
                        path => anyhow::bail!("Unexpected analytics endpoint: {path}"),
                    };
                    Ok(http_client::Response::builder()
                        .status(200)
                        .body(body.into())?)
                }
            }
        });
        let telemetry = cx.update(|cx| {
            set_metrics(cx, false);
            let posthog = PostHog::for_test("phc_test", "https://analytics.example.com").log_err();
            assert!(posthog.is_some());
            let telemetry =
                Telemetry::new_with_posthog(Arc::new(FakeSystemClock::new()), http, posthog, cx);
            telemetry.start(None, Some("installation".into()), "session".into(), cx);
            telemetry.start_posthog(cx);
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: "App Opened".into(),
                event_properties: Default::default(),
            }));
            telemetry
        });
        assert!(telemetry.flush_events_inner().await.is_ok());
        cx.run_until_parked();
        assert_eq!(requests.load(Ordering::SeqCst), 0);

        cx.update(|cx| set_metrics(cx, true));
        cx.run_until_parked();
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        telemetry.report_event(Event::Flexible(FlexibleEvent {
            event_type: "App Opened".into(),
            event_properties: Default::default(),
        }));
        assert!(telemetry.flush_events_inner().await.is_ok());
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        cx.update(|cx| set_metrics(cx, false));
        cx.run_until_parked();
        assert!(telemetry.posthog_flags_task.lock().is_none());
    }

    #[gpui::test]
    async fn test_posthog_opt_out_clears_pending_events_and_flags(cx: &mut TestAppContext) {
        use feature_flags::{FeatureFlag, FeatureFlagAppExt as _, PresenceFlag};

        struct TestFlag;
        impl FeatureFlag for TestFlag {
            const NAME: &'static str = "posthog-consent-test";
            type Value = PresenceFlag;
            fn enabled_for_staff() -> bool {
                false
            }
        }

        init_test(cx);
        let telemetry = cx.update(|cx| {
            set_metrics(cx, true);
            let http = FakeHttpClient::create(|_| async {
                Ok(http_client::Response::builder().status(200).body(
                    r#"{"flags":{"posthog-consent-test":{"enabled":true}},"errorsWhileComputingFlags":false}"#.into(),
                )?)
            });
            let posthog = PostHog::for_test("phc_test", "https://analytics.example.com").log_err();
            assert!(posthog.is_some());
            let telemetry = Telemetry::new_with_posthog(
                Arc::new(FakeSystemClock::new()), http, posthog, cx,
            );
            telemetry.start(None, Some("installation".into()), "session".into(), cx);
            telemetry.start_posthog(cx);
            telemetry
        });
        cx.run_until_parked();
        cx.update(|cx| assert!(cx.has_flag::<TestFlag>()));
        telemetry.report_event(Event::Flexible(FlexibleEvent {
            event_type: "App Opened".into(),
            event_properties: Default::default(),
        }));
        assert!(!telemetry.state.lock().events_queue.is_empty());
        cx.update(|cx| set_metrics(cx, false));
        cx.run_until_parked();
        assert!(is_empty_state(&telemetry));
        assert!(telemetry.state.lock().first_event_timestamp.is_none());
        assert!(telemetry.posthog_flags_task.lock().is_none());
        cx.update(|cx| assert!(!cx.has_flag::<TestFlag>()));
        assert!(telemetry.flush_events_inner().await.is_ok());
    }

    #[gpui::test]
    async fn test_posthog_request_timeout(executor: BackgroundExecutor, cx: &mut TestAppContext) {
        let request = executor.spawn({
            let executor = executor.clone();
            async move {
                with_posthog_timeout(&executor, futures::future::pending::<Result<()>>()).await
            }
        });
        cx.run_until_parked();
        executor.advance_clock(POSTHOG_REQUEST_TIMEOUT);
        assert!(request.await.is_err());
    }

    #[gpui::test]
    async fn test_posthog_without_configuration_never_uses_legacy_endpoint(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);
        let http = FakeHttpClient::create(|request| async move {
            anyhow::bail!(
                "Unexpected network request without PostHog: {}",
                request.uri()
            )
        });
        let telemetry = cx.update(|cx| {
            let telemetry =
                Telemetry::new_with_posthog(Arc::new(FakeSystemClock::new()), http, None, cx);
            telemetry.start(None, Some("installation".into()), "session".into(), cx);
            telemetry.report_event(Event::Flexible(FlexibleEvent {
                event_type: "App Opened".into(),
                event_properties: Default::default(),
            }));
            telemetry
        });
        let result = telemetry.flush_events_inner().await;
        assert!(result.is_ok(), "{result:?}");
    }

    fn set_metrics(cx: &mut App, enabled: bool) {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            let result = store
                .set_user_settings(
                    &serde_json::json!({"telemetry": {"metrics": enabled}}).to_string(),
                    cx,
                )
                .result();
            assert!(result.is_ok(), "{result:?}");
        });
        assert_eq!(TelemetrySettings::get_global(cx).metrics, enabled);
    }

    #[gpui::test]
    async fn test_telemetry_flush_on_max_queue_size(
        executor: BackgroundExecutor,
        cx: &mut TestAppContext,
    ) {
        init_test(cx);
        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let system_id = Some("system_id".to_string());
        let installation_id = Some("installation_id".to_string());
        let session_id = "session_id".to_string();

        let (telemetry, first_date_time, event) = cx.update(|cx| {
            let telemetry = Telemetry::new(clock.clone(), http, cx);

            telemetry.state.lock().max_queue_size = 4;
            telemetry.start(system_id, installation_id, session_id, cx);

            assert!(is_empty_state(&telemetry));

            let first_date_time = clock.utc_now();
            let event_properties = HashMap::from_iter([(
                "test_key".to_string(),
                serde_json::Value::String("test_value".to_string()),
            )]);

            let event = FlexibleEvent {
                event_type: "test".to_string(),
                event_properties,
            };

            (telemetry, first_date_time, event)
        });

        cx.update(|_cx| {
            telemetry.report_event(Event::Flexible(event.clone()));
            assert_eq!(telemetry.state.lock().events_queue.len(), 1);
            assert!(telemetry.state.lock().flush_events_task.is_some());
            assert_eq!(
                telemetry.state.lock().first_event_date_time,
                Some(first_date_time)
            );

            clock.advance(Duration::from_millis(100));

            telemetry.report_event(Event::Flexible(event.clone()));
            assert_eq!(telemetry.state.lock().events_queue.len(), 2);
            assert!(telemetry.state.lock().flush_events_task.is_some());
            assert_eq!(
                telemetry.state.lock().first_event_date_time,
                Some(first_date_time)
            );

            clock.advance(Duration::from_millis(100));

            telemetry.report_event(Event::Flexible(event.clone()));
            assert_eq!(telemetry.state.lock().events_queue.len(), 3);
            assert!(telemetry.state.lock().flush_events_task.is_some());
            assert_eq!(
                telemetry.state.lock().first_event_date_time,
                Some(first_date_time)
            );

            clock.advance(Duration::from_millis(100));

            // Adding a 4th event should cause a flush
            telemetry.report_event(Event::Flexible(event));
        });

        // Run the spawned flush task to completion
        executor.run_until_parked();

        cx.update(|_cx| {
            assert!(is_empty_state(&telemetry));
        });
    }

    #[gpui::test]
    async fn test_telemetry_flush_on_flush_interval(
        executor: BackgroundExecutor,
        cx: &mut TestAppContext,
    ) {
        init_test(cx);
        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let system_id = Some("system_id".to_string());
        let installation_id = Some("installation_id".to_string());
        let session_id = "session_id".to_string();

        cx.update(|cx| {
            let telemetry = Telemetry::new(clock.clone(), http, cx);
            telemetry.state.lock().max_queue_size = 4;
            telemetry.start(system_id, installation_id, session_id, cx);

            assert!(is_empty_state(&telemetry));
            let first_date_time = clock.utc_now();

            let event_properties = HashMap::from_iter([(
                "test_key".to_string(),
                serde_json::Value::String("test_value".to_string()),
            )]);

            let event = FlexibleEvent {
                event_type: "test".to_string(),
                event_properties,
            };

            telemetry.report_event(Event::Flexible(event));
            assert_eq!(telemetry.state.lock().events_queue.len(), 1);
            assert!(telemetry.state.lock().flush_events_task.is_some());
            assert_eq!(
                telemetry.state.lock().first_event_date_time,
                Some(first_date_time)
            );

            let duration = Duration::from_millis(1);

            // Test 1 millisecond before the flush interval limit is met
            executor.advance_clock(FLUSH_INTERVAL - duration);

            assert!(!is_empty_state(&telemetry));

            // Test the exact moment the flush interval limit is met
            executor.advance_clock(duration);

            assert!(is_empty_state(&telemetry));
        });
    }

    #[gpui::test]
    async fn test_report_remote_event_tags_origin(cx: &mut TestAppContext) {
        init_test(cx);
        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();

        let telemetry = cx.update(|cx| {
            let telemetry = Telemetry::new(clock.clone(), http, cx);
            telemetry.start(
                Some("system_id".to_string()),
                Some("installation_id".to_string()),
                "session_id".to_string(),
                cx,
            );
            telemetry
        });

        // Mirror what the remote server forwards: a bare `FlexibleEvent`, which
        // is the type produced by `telemetry::event!` / sent over the queue.
        let event_json = serde_json::to_string(&FlexibleEvent {
            event_type: "fs_watcher_poll".to_string(),
            event_properties: HashMap::from_iter([(
                "path".to_string(),
                serde_json::Value::String("/code/project".to_string()),
            )]),
        })
        .unwrap();

        cx.update(|_| {
            telemetry
                .report_remote_event(
                    &event_json,
                    "ssh",
                    "Linux".to_string(),
                    Some("ubuntu 24.04".to_string()),
                    "aarch64".to_string(),
                )
                .unwrap();
        });

        let queue = telemetry.state.lock().events_queue.clone();
        assert_eq!(queue.len(), 1);
        let Event::Flexible(event) = &queue[0].event;
        assert_eq!(event.event_type, "fs_watcher_poll");
        // Original properties are preserved.
        assert_eq!(
            event.event_properties.get("path"),
            Some(&serde_json::Value::String("/code/project".to_string()))
        );
        // The remote server's OS is attached as properties, since the batch-level
        // OS describes the uploading client rather than the remote host.
        assert_eq!(
            event.event_properties.get("remote"),
            Some(&serde_json::Value::Bool(true))
        );
        assert_eq!(
            event.event_properties.get("remote_connection_type"),
            Some(&serde_json::Value::String("ssh".to_string()))
        );
        assert_eq!(
            event.event_properties.get("remote_os_name"),
            Some(&serde_json::Value::String("Linux".to_string()))
        );
        assert_eq!(
            event.event_properties.get("remote_os_version"),
            Some(&serde_json::Value::String("ubuntu 24.04".to_string()))
        );
        assert_eq!(
            event.event_properties.get("remote_architecture"),
            Some(&serde_json::Value::String("aarch64".to_string()))
        );
    }

    #[gpui::test]
    fn test_project_discovery_does_not_double_report(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let telemetry = cx.update(|cx| Telemetry::new(clock.clone(), http, cx));
        let worktree_id = 1;

        // Scan of empty worktree finds nothing
        test_project_discovery_helper(telemetry.clone(), vec![], Some(vec![]), worktree_id);

        // Files added, second scan of worktree 1 finds project type
        test_project_discovery_helper(
            telemetry.clone(),
            vec!["package.json"],
            Some(vec!["node"]),
            worktree_id,
        );

        // Third scan of worktree does not double report, as we already reported
        test_project_discovery_helper(telemetry, vec!["package.json"], None, worktree_id);
    }

    #[gpui::test]
    fn test_pnpm_project_discovery(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let telemetry = cx.update(|cx| Telemetry::new(clock.clone(), http, cx));

        test_project_discovery_helper(
            telemetry,
            vec!["package.json", "pnpm-lock.yaml"],
            Some(vec!["node", "pnpm"]),
            1,
        );
    }

    #[gpui::test]
    fn test_yarn_project_discovery(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let telemetry = cx.update(|cx| Telemetry::new(clock.clone(), http, cx));

        test_project_discovery_helper(
            telemetry,
            vec!["package.json", "yarn.lock"],
            Some(vec!["node", "yarn"]),
            1,
        );
    }

    #[gpui::test]
    fn test_dotnet_project_discovery(cx: &mut gpui::TestAppContext) {
        init_test(cx);

        let clock = Arc::new(FakeSystemClock::new());
        let http = FakeHttpClient::with_200_response();
        let telemetry = cx.update(|cx| Telemetry::new(clock.clone(), http, cx));

        // Using different worktrees, as production code blocks from reporting a
        // project type for the same worktree multiple times

        test_project_discovery_helper(
            telemetry.clone(),
            vec!["global.json"],
            Some(vec!["dotnet"]),
            1,
        );
        test_project_discovery_helper(
            telemetry.clone(),
            vec!["Directory.Build.props"],
            Some(vec!["dotnet"]),
            2,
        );
        test_project_discovery_helper(
            telemetry.clone(),
            vec!["file.csproj"],
            Some(vec!["dotnet"]),
            3,
        );
        test_project_discovery_helper(
            telemetry.clone(),
            vec!["file.fsproj"],
            Some(vec!["dotnet"]),
            4,
        );
        test_project_discovery_helper(
            telemetry.clone(),
            vec!["file.vbproj"],
            Some(vec!["dotnet"]),
            5,
        );
        test_project_discovery_helper(telemetry.clone(), vec!["file.sln"], Some(vec!["dotnet"]), 6);

        // Each worktree should only send a single project type event, even when
        // encountering multiple files associated with that project type
        test_project_discovery_helper(
            telemetry,
            vec!["global.json", "Directory.Build.props"],
            Some(vec!["dotnet"]),
            7,
        );
    }

    // TODO:
    // Test settings
    // Update FakeHTTPClient to keep track of the number of requests and assert on it

    fn init_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings_store = SettingsStore::test(cx);
            cx.set_global(settings_store);
            set_metrics(cx, true);
        });
    }

    fn is_empty_state(telemetry: &Telemetry) -> bool {
        telemetry.state.lock().events_queue.is_empty()
            && telemetry.state.lock().flush_events_task.is_none()
            && telemetry.state.lock().first_event_date_time.is_none()
    }

    fn test_project_discovery_helper(
        telemetry: Arc<Telemetry>,
        file_paths: Vec<&str>,
        expected_project_types: Option<Vec<&str>>,
        worktree_id_num: usize,
    ) {
        let worktree_id = WorktreeId::from_usize(worktree_id_num);
        let entries: Vec<_> = file_paths
            .into_iter()
            .enumerate()
            .filter_map(|(i, path)| {
                Some((
                    Arc::from(RelPath::unix(path).ok()?),
                    ProjectEntryId::from_proto(i as u64 + 1),
                    PathChange::Added,
                ))
            })
            .collect();
        let updated_entries: UpdatedEntriesSet = Arc::from(entries.as_slice());

        let detected_project_types = telemetry.detect_project_types(worktree_id, &updated_entries);

        let expected_project_types =
            expected_project_types.map(|types| types.iter().map(|&t| t.to_string()).collect());

        assert_eq!(detected_project_types, expected_project_types);
    }
}
