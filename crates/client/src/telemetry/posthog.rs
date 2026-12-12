use anyhow::{Context as _, Result, bail, ensure};
use chrono::{DateTime, Utc};
use futures::AsyncReadExt as _;
use http_client::{AsyncBody, HttpClient, Method, Request};
use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, env, sync::LazyLock};
use telemetry_events::{Event, EventRequestBody};
use url::{Host, Url};

const DEFAULT_HOST: &str = "https://us.i.posthog.com";
const DEFAULT_API_KEY: &str = "phc_CF8iQnQPbBLYAQtjcorwRCEvAuCRocW9c6RHj4925iHM";
const MAX_FLAGS_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
const PLANS: &[&str] = &["free", "pro", "pro_trial", "business", "vip", "student"];
/// Set on an event recorded while signed in; they choose its identity and are never forwarded as properties.
pub(super) const USER_ID: &str = "fanta_user_id";
pub(super) const ORGANIZATION_ID: &str = "fanta_organization_id";
const MAX_PANIC_MESSAGE_CHARACTERS: usize = 500;

static HOME_DIRECTORY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:/Users/|/home/|[a-z]:\\Users\\)[^/\\\s]+").expect("valid regex")
});
static PATH_LIKE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\S*[/\\]\S*").expect("valid regex"));
static REPOSITORY_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^crates/[A-Za-z0-9_\-/]+\.rs(?::\d+){0,2}$").expect("valid regex")
});

#[derive(Clone)]
pub(super) struct PostHog {
    api_key: String,
    host: Url,
}

impl PostHog {
    pub(super) fn from_env() -> Result<Option<Self>> {
        let api_key = environment_value(
            "FANTA_POSTHOG_API_KEY",
            option_env!("FANTA_POSTHOG_API_KEY").or(Some(DEFAULT_API_KEY)),
        )?;
        let host = environment_value("FANTA_POSTHOG_HOST", option_env!("FANTA_POSTHOG_HOST"))?;
        Self::from_configuration(api_key.as_deref(), host.as_deref())
    }

    #[cfg(test)]
    pub(super) fn for_test(api_key: &str, host: &str) -> Result<Self> {
        Self::from_configuration(Some(api_key), Some(host))?.context("PostHog should be configured")
    }

    fn from_configuration(api_key: Option<&str>, host: Option<&str>) -> Result<Option<Self>> {
        let Some(api_key) = api_key else {
            return Ok(None);
        };
        let api_key = api_key.trim();
        ensure!(
            !api_key.is_empty()
                && !api_key
                    .chars()
                    .any(|character| character.is_whitespace() || character.is_control()),
            "FANTA_POSTHOG_API_KEY must be a nonempty public project API key"
        );
        ensure!(
            !api_key.starts_with("phx_") && !api_key.starts_with("phs_"),
            "FANTA_POSTHOG_API_KEY must be a public project API key, not a secret API key"
        );

        let host = Url::parse(host.unwrap_or(DEFAULT_HOST))
            .context("FANTA_POSTHOG_HOST must be a valid URL origin")?;
        let loopback = match host.host() {
            Some(Host::Domain(domain)) => domain == "localhost",
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        ensure!(
            host.scheme() == "https" || (host.scheme() == "http" && loopback),
            "FANTA_POSTHOG_HOST must use HTTPS (HTTP is allowed only for loopback hosts)"
        );
        ensure!(
            host.host().is_some()
                && host.username().is_empty()
                && host.password().is_none()
                && host.path() == "/"
                && host.query().is_none()
                && host.fragment().is_none(),
            "FANTA_POSTHOG_HOST must be an origin without credentials, path, query, or fragment"
        );

        Ok(Some(Self {
            api_key: api_key.to_owned(),
            host,
        }))
    }

    pub(super) async fn capture(
        &self,
        http: &dyn HttpClient,
        request: &EventRequestBody,
        first_event_timestamp: DateTime<Utc>,
    ) -> Result<()> {
        let Some(body) = self.capture_body(request, first_event_timestamp)? else {
            return Ok(());
        };
        let request = self.json_request("/batch/", body)?;
        let response = http.send(request).await.context("Sending PostHog events")?;
        ensure!(
            response.status().is_success(),
            "PostHog event capture failed with HTTP {}",
            response.status()
        );
        Ok(())
    }

    fn capture_body(
        &self,
        request: &EventRequestBody,
        first_event_timestamp: DateTime<Utc>,
    ) -> Result<Option<Value>> {
        let Some(distinct_id) = request
            .installation_id
            .as_deref()
            .filter(|identifier| !identifier.trim().is_empty())
        else {
            return Ok(None);
        };
        let mut batch = Vec::new();
        for wrapper in &request.events {
            let Event::Flexible(event) = &wrapper.event;
            let durable_ai_outcome = event.event_type == "$ai_generation"
                && event
                    .event_properties
                    .contains_key("fanta_event_timestamp_ms");
            let Some(event_properties) = filtered_properties(event) else {
                continue;
            };
            let user_id = account_identifier(event, USER_ID);
            if event.event_type == "$identify" && user_id.is_none() {
                continue;
            }
            let mut properties = Map::from_iter([
                ("distinct_id".into(), json!(user_id.unwrap_or(distinct_id))),
                ("app_version".into(), json!(request.app_version)),
                ("os".into(), json!(request.os_name)),
                ("os_version".into(), json!(request.os_version)),
                ("architecture".into(), json!(request.architecture)),
                ("release_channel".into(), json!(request.release_channel)),
                ("event_source".into(), json!("fanta")),
                ("$lib".into(), json!("fanta-native")),
                ("$process_person_profile".into(), json!(user_id.is_some())),
                ("$geoip_disable".into(), json!(true)),
                ("signed_in".into(), json!(wrapper.signed_in)),
            ]);
            properties.extend(event_properties);
            if event.event_type == "$identify" {
                properties.insert("$anon_distinct_id".into(), json!(distinct_id));
            }
            if event.event_type == "$exception" {
                properties.insert("$exception_list".into(), exception_list(event));
            }
            if user_id.is_some()
                && let Some(organization_id) = account_identifier(event, ORGANIZATION_ID)
            {
                properties.insert("$groups".into(), json!({ "org": organization_id }));
            }
            if let Some(plan) = event
                .event_properties
                .get("plan")
                .filter(|plan| plan.as_str().is_some_and(|plan| PLANS.contains(&plan)))
            {
                properties.insert("plan".into(), plan.clone());
            }
            let session_id = event
                .event_properties
                .get("$session_id")
                .and_then(Value::as_str)
                .or(request.session_id.as_deref());
            if let Some(screen) = event
                .event_properties
                .get("$screen_name")
                .filter(|value| !durable_ai_outcome && safe_string(value))
            {
                properties.insert("$screen_name".into(), screen.clone());
                if let Some(screen) = screen.as_str() {
                    properties.insert(
                        "$current_url".into(),
                        json!(format!("fanta://app/{screen}")),
                    );
                }
            }
            let mut active_flags = Vec::new();
            for (key, value) in &event.event_properties {
                if let Some(flag) = key.strip_prefix("$feature/")
                    && !durable_ai_outcome
                    && !flag.is_empty()
                    && flag.len() <= 128
                    && !flag.chars().any(char::is_control)
                    && (value.is_boolean() || safe_string(value))
                {
                    properties.insert(key.clone(), value.clone());
                    if value != &Value::Bool(false) {
                        active_flags.push(flag.to_owned());
                    }
                }
            }
            if !active_flags.is_empty() {
                active_flags.sort();
                properties.insert("$active_feature_flags".into(), json!(active_flags));
            }
            let offset = chrono::Duration::try_milliseconds(wrapper.milliseconds_since_first_event)
                .context("PostHog event timestamp offset is out of range")?;
            let mut timestamp = first_event_timestamp
                .checked_add_signed(offset)
                .context("PostHog event timestamp is out of range")?;
            if event.event_type == "$ai_generation" {
                if let Some(milliseconds) = event
                    .event_properties
                    .get("fanta_event_timestamp_ms")
                    .and_then(Value::as_i64)
                {
                    timestamp = DateTime::<Utc>::from_timestamp_millis(milliseconds)
                        .context("Invalid AI event timestamp")?;
                }
            }
            if let Some(session_id) = session_id.filter(|value| {
                !durable_ai_outcome
                    && uuid::Uuid::parse_str(value).is_ok_and(|id| {
                        id.get_version_num() == 7
                            && id.get_timestamp().is_some_and(|session_start| {
                                let (seconds, nanos) = session_start.to_unix();
                                let session_millis =
                                    (seconds as i64) * 1000 + (nanos as i64) / 1_000_000;
                                let elapsed = timestamp.timestamp_millis() - session_millis;
                                (0..24 * 60 * 60 * 1000).contains(&elapsed)
                            })
                    })
            }) {
                properties.insert("$session_id".into(), json!(session_id));
            }
            let event_uuid = event
                .event_properties
                .get("$insert_id")
                .and_then(Value::as_str)
                .and_then(|value| uuid::Uuid::parse_str(value).ok())
                .unwrap_or_else(uuid::Uuid::now_v7);
            batch.push(json!({
                "event": event.event_type,
                "properties": properties,
                "timestamp": timestamp,
                "uuid": event_uuid,
            }));
            if event.event_properties.get("fanta_screen_changed") == Some(&Value::Bool(true)) {
                let screen_uuid = uuid::Uuid::new_v5(&event_uuid, b"screen");
                batch.push(json!({"event":"$screen", "properties": properties, "timestamp":timestamp, "uuid": screen_uuid}));
            }
        }
        if batch.is_empty() {
            return Ok(None);
        }
        Ok(Some(json!({ "api_key": self.api_key, "batch": batch })))
    }

    pub(super) async fn fetch_flags(
        &self,
        http: &dyn HttpClient,
        distinct_id: &str,
        person_properties: Value,
    ) -> Result<HashMap<String, Value>> {
        ensure!(
            !distinct_id.trim().is_empty(),
            "PostHog flag evaluation requires an installation ID"
        );
        ensure!(
            person_properties.is_object(),
            "PostHog flag evaluation properties must be an object"
        );
        let request = self.json_request(
            "/flags?v=2",
            json!({
                "api_key": self.api_key,
                "distinct_id": distinct_id,
                "person_properties": person_properties,
                "geoip_disable": true,
            }),
        )?;
        let response = http
            .send(request)
            .await
            .context("Fetching PostHog feature flags")?;
        ensure!(
            response.status().is_success(),
            "PostHog feature flag evaluation failed with HTTP {}",
            response.status()
        );
        let mut body = Vec::new();
        response
            .into_body()
            .take(MAX_FLAGS_RESPONSE_BYTES + 1)
            .read_to_end(&mut body)
            .await
            .context("Reading PostHog feature flags")?;
        ensure!(
            body.len() as u64 <= MAX_FLAGS_RESPONSE_BYTES,
            "PostHog feature flag response is too large"
        );
        parse_flags(&body)
    }

    fn json_request(&self, path: &str, body: Value) -> Result<Request<AsyncBody>> {
        Ok(Request::builder()
            .method(Method::POST)
            .uri(self.host.join(path)?.as_str())
            .header("Content-Type", "application/json")
            .body(serde_json::to_vec(&body)?.into())?)
    }
}

/// PostHog's error-tracking shape for one panic: its scrubbed message and its source location
/// as the only frame.
fn exception_list(event: &telemetry::Event) -> Value {
    let text = |key: &str| {
        event
            .event_properties
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let function = text("exception_function");
    let mut frame = json!({
        "platform": "custom",
        "lang": "rust",
        "function": if function.is_empty() || PATH_LIKE.is_match(function) || function.len() > 512 {
            "<unknown>"
        } else {
            function
        },
        "filename": scrub_source_file(text("exception_file")),
        "in_app": true,
        "resolved": true,
    });
    if let Some(line) = event
        .event_properties
        .get("exception_line")
        .and_then(Value::as_u64)
    {
        frame["lineno"] = json!(line);
    }
    json!([{
        "type": "panic",
        "value": scrub_panic_message(text("exception_message")),
        "mechanism": { "handled": false, "synthetic": false },
        "stacktrace": { "type": "raw", "frames": [frame] },
    }])
}

/// A panic message with every file path outside the repository's own sources removed.
/// Home directories become `~` first, so a path with spaces loses its user name too.
fn scrub_panic_message(message: &str) -> String {
    let message = HOME_DIRECTORY.replace_all(message, "~");
    let message = PATH_LIKE.replace_all(&message, |captures: &Captures| {
        let token = &captures[0];
        if is_repository_source(token) {
            token.to_owned()
        } else {
            "<path>".to_owned()
        }
    });
    message
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_PANIC_MESSAGE_CHARACTERS)
        .collect()
}

fn scrub_source_file(file: &str) -> String {
    if is_repository_source(file) {
        return file.to_owned();
    }
    // A dependency's path names the machine that built the app; its file name is enough.
    let name = file.rsplit(['/', '\\']).next().unwrap_or_default();
    format!("<external>/{name}")
}

fn is_repository_source(token: &str) -> bool {
    REPOSITORY_SOURCE
        .is_match(token.trim_matches(|character: char| !character.is_ascii_alphanumeric()))
}

/// An account or organization id as the backend issues them. Anything else, such as an email, is not an id.
fn account_identifier<'a>(event: &'a telemetry::Event, key: &str) -> Option<&'a str> {
    event
        .event_properties
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "-_".contains(character))
        })
}

fn safe_string(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|value| value.len() <= 512 && !value.chars().any(char::is_control))
}

fn filtered_properties(event: &telemetry::Event) -> Option<Map<String, Value>> {
    let (strings, numbers, booleans): (&[&str], &[&str], &[&str]) = match event.event_type.as_str()
    {
        "App Opened"
        | "App First Opened"
        | "App First Opened For Release Channel"
        | "App Closed"
        | "$identify" => (&[], &[], &[]),
        "Project Opened" => (&["project_type"], &[], &[]),
        "Action Invoked" | "Fanta Action Invoked" => (&["action"], &[], &[]),
        "Panel Button Clicked" => (&["name"], &[], &[]),
        "Fanta Button Clicked" => (&["button"], &[], &[]),
        "$feature_flag_called" => (
            &["$feature_flag", "$feature_flag_response"],
            &[],
            &["$feature_flag_response"],
        ),
        "Fanta Workflow" => (
            &["workflow", "phase", "source", "surface", "format"],
            &[
                "duration_ms",
                "page_count",
                "node_count",
                "asset_count",
                "file_count",
                "request_count",
                "format_count",
                "selection_count",
            ],
            &[],
        ),
        "Fanta Document Edited" => (
            &["source"],
            &["page_count", "node_count", "selection_count"],
            &[],
        ),
        "Fanta History Applied" | "Fanta Prototype Interaction" => (&["action"], &[], &[]),
        "Fanta Settings Viewed" => (&["page"], &[], &[]),
        "Fanta Settings Closed" => (&[], &[], &[]),
        "Fanta Upgrade Prompt" => (&["reason", "surface"], &[], &[]),
        // The message and location reach PostHog only through `exception_list`, which scrubs them.
        "$exception" => (&["crashed_version"], &[], &[]),
        "Fanta AI Feedback" => (
            &[
                "outcome",
                "source",
                "generation_kind",
                "model",
                "$ai_trace_id",
            ],
            &["output_count"],
            &[],
        ),
        "Fanta AI Generation Started"
        | "Fanta External AI Request Started"
        | "$ai_generation"
        | "$ai_span" => (
            &[
                "$ai_trace_id",
                "$ai_session_id",
                "$ai_span_id",
                "$ai_parent_id",
                "$ai_span_name",
                "$ai_model",
                "$ai_provider",
                "$ai_stop_reason",
                "status",
                "tool_name",
                "completion_intent",
                "generation_kind",
                "source",
            ],
            &[
                "$ai_latency",
                "$ai_time_to_first_token",
                "$ai_input_tokens",
                "$ai_output_tokens",
                "$ai_cache_read_input_tokens",
                "$ai_cache_creation_input_tokens",
                "$ai_total_cost_usd",
                "$ai_input_cost_usd",
                "$ai_output_cost_usd",
                "$ai_http_status",
                "attempt",
                "tool_call_count",
                "output_count",
                "billed_credits",
            ],
            &[
                "$ai_is_error",
                "$ai_stream",
                "$ai_cache_reporting_exclusive",
                "$ai_cost_passthrough",
            ],
        ),
        "Assistant Invoked"
        | "Assistant Responded"
        | "Assistant Response Accepted"
        | "Assistant Response Rejected" => (
            &["kind", "phase", "model", "model_provider", "language_name"],
            &[],
            &[],
        ),
        "Editor Edited" => (&["environment"], &["duration"], &["is_via_ssh"]),
        "Settings Changed" => (&["setting"], &[], &[]),
        "Agent Panel Add Project Clicked" | "Subagent Stopped" | "Subagent Maximized" => {
            (&[], &[], &[])
        }
        "Agent Panel Side Changed" => (&["side"], &[], &[]),
        "Follow Agent Selected" => (&[], &[], &["following"]),
        "Subagent Toggled" => (&[], &[], &["expanded"]),
        _ => return None,
    };
    let mut properties = Map::new();
    for key in strings {
        if let Some(value) = event
            .event_properties
            .get(*key)
            .filter(|value| safe_string(value))
        {
            properties.insert((*key).into(), value.clone());
        }
    }
    for key in numbers {
        if let Some(value) = event.event_properties.get(*key).filter(|value| {
            value
                .as_f64()
                .is_some_and(|number| number.is_finite() && number >= 0.0)
        }) {
            properties.insert((*key).into(), value.clone());
        }
    }
    for key in booleans {
        if let Some(value) = event
            .event_properties
            .get(*key)
            .filter(|value| value.is_boolean())
        {
            properties.insert((*key).into(), value.clone());
        }
    }
    if event.event_type.starts_with("$ai_")
        && event.event_properties.get("$ai_session_id") == Some(&Value::Null)
    {
        properties.insert("$ai_session_id".into(), Value::Null);
    }
    Some(properties)
}

pub(super) fn screen_name(event: &telemetry::Event) -> Option<&'static str> {
    let value = match event.event_type.as_str() {
        "App Opened" | "App First Opened" | "App First Opened For Release Channel" => {
            return Some("launch");
        }
        "Fanta Action Invoked" => event.event_properties.get("action")?.as_str()?,
        "Fanta Settings Viewed" => {
            return match event.event_properties.get("page")?.as_str()? {
                "general" => Some("settings.general"),
                "appearance" => Some("settings.appearance"),
                "canvas" => Some("settings.canvas"),
                "editor" => Some("settings.editor"),
                "ai_models" => Some("settings.ai_models"),
                "mcp_tools" => Some("settings.mcp_tools"),
                "account" => Some("settings.account"),
                "privacy" => Some("settings.privacy"),
                "billing" => Some("settings.billing"),
                "usage" => Some("settings.usage"),
                "plans" => Some("settings.plans"),
                "activity" => Some("settings.activity"),
                _ => None,
            };
        }
        _ => return None,
    };
    match value {
        "editor.mode.Design" => Some("editor.design"),
        "editor.mode.Prototype" => Some("editor.prototype"),
        "editor.mode.Motion" => Some("editor.motion"),
        "editor.mode.Draw" => Some("editor.draw"),
        "editor.mode.Dev" => Some("editor.dev"),
        "editor.mode.Code" => Some("editor.code"),
        "editor.mode.Comments" => Some("editor.comments"),
        "editor.mode.Build" => Some("editor.build"),
        "editor.workspace.Canvas" => Some("workspace.canvas"),
        "editor.workspace.Variables" => Some("workspace.variables"),
        "editor.workspace.Code" => Some("workspace.code"),
        _ => None,
    }
}

fn environment_value(name: &str, built_in: Option<&str>) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(built_in.map(str::to_owned)),
        Err(error) => Err(error).with_context(|| format!("Reading {name}")),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FlagsResponse {
    flags: HashMap<String, FlagValue>,
    errors_while_computing_flags: bool,
    #[serde(default)]
    quota_limited: Vec<String>,
}

#[derive(Deserialize)]
struct FlagValue {
    enabled: bool,
    variant: Option<String>,
}

fn parse_flags(body: &[u8]) -> Result<HashMap<String, Value>> {
    let response: FlagsResponse =
        serde_json::from_slice(body).context("Invalid PostHog feature flag response")?;
    ensure!(
        !response.errors_while_computing_flags,
        "PostHog could not evaluate all feature flags"
    );
    ensure!(
        !response
            .quota_limited
            .iter()
            .any(|product| product == "feature_flags"),
        "PostHog feature flag evaluation is quota limited"
    );
    let mut flags = HashMap::new();
    for (key, flag) in response.flags {
        ensure!(
            !key.is_empty(),
            "PostHog returned an empty feature flag key"
        );
        let value = match (flag.enabled, flag.variant) {
            (false, _) => Value::Bool(false),
            (true, None) => Value::Bool(true),
            (true, Some(variant)) if !variant.is_empty() => Value::String(variant),
            (true, Some(_)) => bail!("PostHog returned an empty feature flag variant"),
        };
        flags.insert(key, value);
    }
    Ok(flags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use http_client::{FakeHttpClient, Response};
    use telemetry_events::{EventWrapper, FlexibleEvent};
    const TEST_SESSION_ID: &str = "01a15408-6a00-7000-8000-000000000001";

    fn posthog() -> Result<PostHog> {
        PostHog::from_configuration(Some("phc_public_project_key"), None)?
            .context("PostHog should be configured")
    }

    fn event(event_type: &str, offset: i64, properties: Value) -> Result<EventWrapper> {
        Ok(EventWrapper {
            signed_in: true,
            milliseconds_since_first_event: offset,
            event: Event::Flexible(FlexibleEvent {
                event_type: event_type.into(),
                event_properties: serde_json::from_value(properties)?,
            }),
        })
    }

    fn request(events: Vec<EventWrapper>) -> EventRequestBody {
        EventRequestBody {
            system_id: Some("private-system-id".into()),
            installation_id: Some("installation-id".into()),
            session_id: Some(TEST_SESSION_ID.into()),
            metrics_id: Some("private-user-id".into()),
            is_staff: Some(true),
            app_version: "1.0.0".into(),
            os_name: "macOS".into(),
            os_version: Some("26.0".into()),
            architecture: "aarch64".into(),
            release_channel: Some("stable".into()),
            events,
        }
    }

    #[test]
    fn configuration_requires_a_public_key_and_secure_origin() -> Result<()> {
        assert!(PostHog::from_configuration(None, Some("invalid"))?.is_none());
        for api_key in ["", "  ", "phx_secret", "phs_secret", "invalid key"] {
            assert!(PostHog::from_configuration(Some(api_key), None).is_err());
        }
        for host in [
            "https://us.i.posthog.com",
            "https://eu.i.posthog.com/",
            "https://analytics.example.com:8443",
            "http://localhost:8000",
            "http://127.0.0.1:8000",
            "http://[::1]:8000",
        ] {
            assert!(PostHog::from_configuration(Some("phc_key"), Some(host))?.is_some());
        }
        for host in [
            "not a URL",
            "http://us.i.posthog.com",
            "http://localhost.example.com",
            "ftp://localhost",
            "https://user:password@example.com",
            "https://example.com/analytics",
            "https://example.com?token=secret",
            "https://example.com#fragment",
        ] {
            assert!(PostHog::from_configuration(Some("phc_key"), Some(host)).is_err());
        }
        Ok(())
    }

    #[test]
    fn capture_filters_private_properties_and_preserves_event_timestamps() -> Result<()> {
        let first_timestamp = "2026-10-19T12:00:00Z".parse()?;
        let request = request(vec![
            event("App Opened", 0, json!({ "email": "private@example.com" }))?,
            event(
                "Fanta Button Clicked",
                1500,
                json!({ "button": "save", "path": "/private/file", "$set": { "email": "private@example.com" } }),
            )?,
            event("Unknown Event", 2000, json!({ "text": "private input" }))?,
        ]);
        let mut body = posthog()?
            .capture_body(&request, first_timestamp)?
            .context("Expected allowlisted events")?;
        for event in body
            .get_mut("batch")
            .and_then(Value::as_array_mut)
            .context("Expected batch")?
        {
            let event_uuid = event
                .as_object_mut()
                .context("Expected event")?
                .remove("uuid")
                .context("Expected event UUID")?;
            assert!(
                uuid::Uuid::parse_str(event_uuid.as_str().context("Expected UUID string")?).is_ok()
            );
        }
        let properties = json!({
            "distinct_id": "installation-id",
            "app_version": "1.0.0",
            "os": "macOS",
            "os_version": "26.0",
            "architecture": "aarch64",
            "release_channel": "stable",
            "$session_id": TEST_SESSION_ID,
            "event_source": "fanta",
            "$lib": "fanta-native",
            "$process_person_profile": false,
            "$geoip_disable": true,
            "signed_in": true,
        });
        let mut button_properties = properties.clone();
        button_properties
            .as_object_mut()
            .context("Expected object")?
            .insert("button".into(), json!("save"));
        assert_eq!(
            body,
            json!({
                "api_key": "phc_public_project_key",
                "batch": [
                    { "event": "App Opened", "timestamp": "2026-10-19T12:00:00Z", "properties": properties },
                    { "event": "Fanta Button Clicked", "timestamp": "2026-10-19T12:00:01.500Z", "properties": button_properties },
                ],
            })
        );
        Ok(())
    }

    #[test]
    fn capture_attaches_account_state_as_fixed_values_only() -> Result<()> {
        let mut signed_out = event("App Opened", 0, json!({ "plan": "pro" }))?;
        signed_out.signed_in = false;
        let request = request(vec![
            signed_out,
            event("App Opened", 0, json!({ "plan": "private organization name" }))?,
            event("App Opened", 0, json!({}))?,
        ]);
        let body = posthog()?
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Expected allowlisted events")?;
        let account_state = body["batch"]
            .as_array()
            .context("Expected batch")?
            .iter()
            .map(|event| {
                let properties = &event["properties"];
                assert!(!properties.to_string().contains("private"));
                (properties["signed_in"].clone(), properties.get("plan").cloned())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            account_state,
            [
                (json!(false), Some(json!("pro"))),
                (json!(true), None),
                (json!(true), None),
            ]
        );
        Ok(())
    }

    #[test]
    fn capture_links_signed_in_events_to_the_account_and_its_organization() -> Result<()> {
        let request = request(vec![
            event("$identify", 0, json!({ "fanta_user_id": "user-id" }))?,
            event(
                "App Opened",
                0,
                json!({ "fanta_user_id": "user-id", "fanta_organization_id": "organization-id" }),
            )?,
            event("App Opened", 0, json!({ "fanta_organization_id": "organization-id" }))?,
            event("App Opened", 0, json!({ "fanta_user_id": "private@example.com" }))?,
            event("$identify", 0, json!({ "fanta_user_id": "private@example.com" }))?,
            event("$identify", 0, json!({}))?,
        ]);
        let body = posthog()?
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Expected allowlisted events")?;
        let identities = body["batch"]
            .as_array()
            .context("Expected batch")?
            .iter()
            .map(|event| {
                let properties = &event["properties"];
                let text = properties.to_string();
                assert!(!text.contains("fanta_user_id") && !text.contains("private"));
                (
                    event["event"].clone(),
                    properties["distinct_id"].clone(),
                    properties["$process_person_profile"].clone(),
                    properties.get("$anon_distinct_id").cloned(),
                    properties.get("$groups").cloned(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            identities,
            [
                (
                    json!("$identify"),
                    json!("user-id"),
                    json!(true),
                    Some(json!("installation-id")),
                    None
                ),
                (
                    json!("App Opened"),
                    json!("user-id"),
                    json!(true),
                    None,
                    Some(json!({ "org": "organization-id" }))
                ),
                (json!("App Opened"), json!("installation-id"), json!(false), None, None),
                (json!("App Opened"), json!("installation-id"), json!(false), None, None),
            ]
        );
        Ok(())
    }

    #[test]
    fn panic_messages_lose_private_paths_and_keep_repository_sources() {
        let scrubbed = scrub_panic_message(
            "could not open /Users/jean/secret.fnx: No such file\n\
             at (crates/fig_viewer/src/document.rs:12:5), then \"/Users/jean/My Designs/plan.fnx\" \
             and C:\\Users\\jean\\notes.txt and /home/jean/.config/fanta/settings.json",
        );
        assert_eq!(
            scrubbed,
            "could not open <path> No such file at (crates/fig_viewer/src/document.rs:12:5), \
             then <path> <path> and <path> and <path>"
        );
        for private in ["jean", "secret", "plan.fnx", "notes", "settings.json", "/Users", "/home"] {
            assert!(!scrubbed.contains(private), "{private} survived: {scrubbed}");
        }
        assert_eq!(
            scrub_panic_message(&"a".repeat(2000)).chars().count(),
            MAX_PANIC_MESSAGE_CHARACTERS
        );
        assert_eq!(
            scrub_source_file("crates/fig_viewer/src/view.rs"),
            "crates/fig_viewer/src/view.rs"
        );
        assert_eq!(
            scrub_source_file("/Users/builder/.cargo/registry/src/index/tokio-1.40.0/src/park.rs"),
            "<external>/park.rs"
        );
        assert_eq!(scrub_source_file("crates/../../secret.rs"), "<external>/secret.rs");
    }

    #[test]
    fn capture_reports_a_panic_as_one_scrubbed_exception() -> Result<()> {
        let request = request(vec![event(
            "$exception",
            0,
            json!({
                "exception_message": "called `Option::unwrap()` on a `None` value in /Users/jean/secret.fnx",
                "exception_file": "crates/fig_viewer/src/view.rs",
                "exception_line": 5870,
                "exception_function": "fig_viewer::view::FigView::start_prototype",
                "crashed_version": "2.0.0",
                "backtrace": "private frames",
            }),
        )?]);
        let body = posthog()?
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Expected the exception")?;
        let properties = &body["batch"][0]["properties"];
        assert_eq!(body["batch"][0]["event"], "$exception");
        assert_eq!(properties["crashed_version"], "2.0.0");
        assert_eq!(
            properties["$exception_list"],
            json!([{
                "type": "panic",
                "value": "called `Option::unwrap()` on a `None` value in <path>",
                "mechanism": { "handled": false, "synthetic": false },
                "stacktrace": { "type": "raw", "frames": [{
                    "platform": "custom",
                    "lang": "rust",
                    "function": "fig_viewer::view::FigView::start_prototype",
                    "filename": "crates/fig_viewer/src/view.rs",
                    "lineno": 5870,
                    "in_app": true,
                    "resolved": true,
                }] },
            }])
        );
        let text = properties.to_string();
        for private in ["jean", "secret", "exception_message", "backtrace", "private"] {
            assert!(!text.contains(private), "{private} was forwarded");
        }
        Ok(())
    }

    #[test]
    fn conversion_schemas_keep_fixed_identifiers_and_drop_message_text() -> Result<()> {
        let prompt = filtered_properties(&telemetry::Event {
            event_type: "Fanta Upgrade Prompt".into(),
            event_properties: serde_json::from_value(json!({
                "reason":"no_credits", "surface":"agent_panel",
                "message":"private error text", "account_id":"private-user-id",
            }))?,
        })
        .context("Expected upgrade prompt schema")?;
        assert_eq!(
            prompt,
            serde_json::from_value::<Map<String, Value>>(
                json!({"reason":"no_credits","surface":"agent_panel"})
            )?
        );
        for (workflow, phase) in [("sign_in", "canceled"), ("sign_out", "completed")] {
            let properties = filtered_properties(&telemetry::Event {
                event_type: "Fanta Workflow".into(),
                event_properties: serde_json::from_value(json!({
                    "workflow":workflow, "phase":phase, "source":"settings",
                    "surface":"agent_panel", "email":"private@example.com",
                }))?,
            })
            .context("Expected workflow schema")?;
            assert_eq!(
                properties,
                serde_json::from_value::<Map<String, Value>>(json!({
                    "workflow":workflow, "phase":phase, "source":"settings", "surface":"agent_panel",
                }))?
            );
        }
        Ok(())
    }

    #[test]
    fn capture_skips_unknown_events_and_requires_installation_identity() -> Result<()> {
        let posthog = posthog()?;
        let first_timestamp = "2026-10-19T12:00:00Z".parse()?;
        let mut request = request(vec![event("Unknown Event", 0, json!({}))?]);
        assert!(posthog.capture_body(&request, first_timestamp)?.is_none());
        request.events = vec![event("App Opened", 0, json!({}))?];
        request.installation_id = None;
        assert!(posthog.capture_body(&request, first_timestamp)?.is_none());
        request.installation_id = Some(String::new());
        assert!(posthog.capture_body(&request, first_timestamp)?.is_none());
        request.installation_id = Some("installation-id".into());
        request.events = vec![event("App Opened", i64::MAX, json!({}))?];
        assert!(posthog.capture_body(&request, first_timestamp).is_err());
        Ok(())
    }

    #[test]
    fn product_and_ai_schemas_filter_content_and_invalid_measurements() -> Result<()> {
        let workflow = filtered_properties(&telemetry::Event {
            event_type: "Fanta Workflow".into(),
            event_properties: serde_json::from_value(json!({
                "workflow":"export", "phase":"failed", "source":"canvas", "format":"png",
                "duration_ms":42, "page_count":-1, "node_count":"private text", "path":"/private/file",
                "error":"private content",
            }))?,
        }).context("Expected workflow schema")?;
        assert_eq!(
            workflow,
            serde_json::from_value::<Map<String, Value>>(
                json!({"workflow":"export","phase":"failed","source":"canvas","format":"png","duration_ms":42})
            )?
        );
        let generation = filtered_properties(&telemetry::Event {
            event_type: "$ai_generation".into(),
            event_properties: serde_json::from_value(json!({
                "$ai_model":"claude-sonnet", "$ai_provider":"anthropic", "$ai_latency":1.25,
                "$ai_input_tokens":123, "$ai_output_tokens":45, "$ai_session_id":null,
                "$ai_is_error":true, "$ai_input":[{"content":"secret prompt"}],
                "$ai_output_choices":[{"content":"secret completion"}], "$ai_error":"secret error",
                "$ai_total_cost_usd":-2, "tool_call_count":"secret", "status":"failed",
            }))?,
        })
        .context("Expected AI schema")?;
        assert_eq!(
            generation,
            serde_json::from_value::<Map<String, Value>>(json!({
                "$ai_model":"claude-sonnet", "$ai_provider":"anthropic", "$ai_latency":1.25,
                "$ai_input_tokens":123, "$ai_output_tokens":45, "$ai_session_id":null,
                "$ai_is_error":true, "status":"failed",
            }))?
        );
        Ok(())
    }

    #[test]
    fn capture_preserves_event_time_flags_sessions_and_screen_identity() -> Result<()> {
        let event_id = uuid::Uuid::now_v7();
        let request = request(vec![event(
            "Fanta Action Invoked",
            0,
            json!({
                "action":"editor.mode.Design", "$session_id": TEST_SESSION_ID,
                "$insert_id": event_id, "$screen_name":"editor.design", "fanta_screen_changed":true,
                "$feature/design-test":"treatment", "$feature/disabled":false,
                "prompt":"private content",
            }),
        )?]);
        let posthog = posthog()?;
        let timestamp = "2026-10-19T12:00:00Z".parse()?;
        let first = posthog
            .capture_body(&request, timestamp)?
            .context("Batch")?;
        let second = posthog
            .capture_body(&request, timestamp)?
            .context("Batch")?;
        assert_eq!(first, second);
        let batch = first
            .get("batch")
            .and_then(Value::as_array)
            .context("Events")?;
        assert_eq!(batch.len(), 2);
        let primary = batch.first().context("Primary")?;
        assert_eq!(primary.get("uuid"), Some(&json!(event_id)));
        let properties = primary.get("properties").context("Properties")?;
        assert_eq!(properties.get("$session_id"), Some(&json!(TEST_SESSION_ID)));
        assert_eq!(
            properties.get("$feature/design-test"),
            Some(&json!("treatment"))
        );
        assert_eq!(
            properties.get("$active_feature_flags"),
            Some(&json!(["design-test"]))
        );
        assert!(properties.get("prompt").is_none());
        let screen = batch.get(1).context("Screen")?;
        assert_eq!(screen.get("event"), Some(&json!("$screen")));
        assert_ne!(primary.get("uuid"), screen.get("uuid"));
        Ok(())
    }

    #[test]
    fn capture_omits_legacy_uuid_v4_session_ids() -> Result<()> {
        let mut request = request(vec![event("App Opened", 0, json!({}))?]);
        request.session_id = Some(uuid::Uuid::new_v4().to_string());
        let body = posthog()?
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Batch")?;
        assert!(
            body.get("batch")
                .and_then(Value::as_array)
                .and_then(|batch| batch.first())
                .and_then(|event| event.get("properties"))
                .context("Properties")?
                .get("$session_id")
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn recovered_ai_events_preserve_receipt_time_without_invalid_session_attribution() -> Result<()>
    {
        let receipt_time = "2026-10-19T10:00:00Z".parse::<DateTime<Utc>>()?;
        let event_id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, b"stable-media-job");
        let request = request(vec![event(
            "$ai_generation",
            0,
            json!({
                "$insert_id":event_id, "$session_id":TEST_SESSION_ID,
            "$ai_model":"image-model", "status":"succeeded", "$feature/test":"current-variant", "$screen_name":"settings.billing",
                "fanta_event_timestamp_ms":receipt_time.timestamp_millis(), "billed_credits":5,
            }),
        )?]);
        let posthog = posthog()?;
        let first = posthog
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Batch")?;
        let second = posthog
            .capture_body(&request, "2026-10-19T15:00:00Z".parse()?)?
            .context("Batch")?;
        assert_eq!(first, second);
        let event = first
            .get("batch")
            .and_then(Value::as_array)
            .and_then(|batch| batch.first())
            .context("Event")?;
        assert_eq!(event.get("timestamp"), Some(&json!(receipt_time)));
        let properties = event.get("properties").context("Properties")?;
        assert!(properties.get("$session_id").is_none());
        assert!(properties.get("fanta_event_timestamp_ms").is_none());
        assert!(properties.get("$feature/test").is_none());
        assert!(properties.get("$screen_name").is_none());
        assert_eq!(properties.get("billed_credits"), Some(&json!(5)));
        Ok(())
    }

    #[test]
    fn capture_preserves_boolean_and_variant_flag_exposures() -> Result<()> {
        let request = request(vec![
            event(
                "$feature_flag_called",
                0,
                json!({ "$feature_flag": "test", "$feature_flag_response": false, "email": "private@example.com" }),
            )?,
            event(
                "$feature_flag_called",
                1000,
                json!({ "$feature_flag": "experiment", "$feature_flag_response": "treatment" }),
            )?,
        ]);
        let body = posthog()?
            .capture_body(&request, "2026-10-19T12:00:00Z".parse()?)?
            .context("Expected flag exposures")?;
        let events = body
            .get("batch")
            .and_then(Value::as_array)
            .context("Expected batch")?;
        for (event, expected_response) in events.iter().zip([json!(false), json!("treatment")]) {
            let properties = event.get("properties").context("Expected properties")?;
            assert_eq!(
                properties.get("$feature_flag_response"),
                Some(&expected_response)
            );
            assert!(properties.get("$feature_flag").is_some());
            assert!(properties.get("email").is_none());
        }
        assert_eq!(events.len(), 2);
        Ok(())
    }

    #[test]
    fn flags_parse_boolean_and_variant_values() -> Result<()> {
        let flags = parse_flags(&serde_json::to_vec(&json!({
            "flags": {
                "enabled": { "enabled": true },
                "disabled": { "enabled": false, "variant": "ignored" },
                "experiment": { "enabled": true, "variant": "treatment" },
            },
            "errorsWhileComputingFlags": false,
        }))?)?;
        assert_eq!(
            flags,
            HashMap::from([
                ("enabled".into(), json!(true)),
                ("disabled".into(), json!(false)),
                ("experiment".into(), json!("treatment")),
            ])
        );
        Ok(())
    }

    #[test]
    fn flags_reject_partial_quota_limited_and_malformed_responses() -> Result<()> {
        for response in [
            json!({ "flags": {}, "errorsWhileComputingFlags": true }),
            json!({ "flags": {}, "errorsWhileComputingFlags": false, "quotaLimited": ["feature_flags"] }),
            json!({ "flags": {} }),
            json!({ "errorsWhileComputingFlags": false }),
            json!({ "flags": { "invalid": { "enabled": "true" } }, "errorsWhileComputingFlags": false }),
            json!({ "flags": { "invalid": { "enabled": true, "variant": 1 } }, "errorsWhileComputingFlags": false }),
            json!({ "flags": { "invalid": { "enabled": true, "variant": "" } }, "errorsWhileComputingFlags": false }),
        ] {
            assert!(parse_flags(&serde_json::to_vec(&response)?).is_err());
        }
        assert!(parse_flags(b"not JSON").is_err());
        Ok(())
    }

    #[test]
    fn requests_use_the_capture_and_flags_endpoints() -> Result<()> {
        block_on(async {
            let http = FakeHttpClient::create(|mut request| async move {
                assert_eq!(request.method(), Method::POST);
                assert_eq!(
                    request
                        .headers()
                        .get("Content-Type")
                        .context("Content type")?,
                    "application/json"
                );
                let mut body = Vec::new();
                request.body_mut().read_to_end(&mut body).await?;
                let body: Value = serde_json::from_slice(&body)?;
                assert_eq!(body.get("api_key"), Some(&json!("phc_public_project_key")));
                match request.uri().path_and_query().context("Endpoint")?.as_str() {
                    "/batch/" => Ok(Response::builder().status(200).body(AsyncBody::empty())?),
                    "/flags?v=2" => {
                        assert_eq!(body.get("distinct_id"), Some(&json!("installation-id")));
                        assert_eq!(
                            body.get("person_properties"),
                            Some(&json!({ "app_version": "1.0.0" }))
                        );
                        Ok(Response::builder().status(200).body(AsyncBody::from(
                            r#"{"flags":{"test":{"enabled":true}},"errorsWhileComputingFlags":false}"#,
                        ))?)
                    }
                    endpoint => bail!("Unexpected endpoint: {endpoint}"),
                }
            });
            let posthog = posthog()?;
            posthog
                .capture(
                    http.as_ref(),
                    &request(vec![event("App Opened", 0, json!({}))?]),
                    "2026-10-19T12:00:00Z".parse()?,
                )
                .await?;
            let flags = posthog
                .fetch_flags(
                    http.as_ref(),
                    "installation-id",
                    json!({ "app_version": "1.0.0" }),
                )
                .await?;
            assert_eq!(flags.get("test"), Some(&json!(true)));
            Ok(())
        })
    }

    #[test]
    fn http_errors_propagate_for_capture_and_flags() -> Result<()> {
        block_on(async {
            let http = FakeHttpClient::create(|_| async move {
                Ok(Response::builder().status(503).body(AsyncBody::empty())?)
            });
            let posthog = posthog()?;
            assert!(
                posthog
                    .capture(
                        http.as_ref(),
                        &request(vec![event("App Opened", 0, json!({}))?]),
                        "2026-10-19T12:00:00Z".parse()?,
                    )
                    .await
                    .is_err()
            );
            assert!(
                posthog
                    .fetch_flags(http.as_ref(), "installation-id", json!({}))
                    .await
                    .is_err()
            );
            Ok(())
        })
    }
}
