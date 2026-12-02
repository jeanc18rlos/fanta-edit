#[cfg(any(test, feature = "test-support"))]
pub mod test;

mod llm_token;
mod proxy;
pub mod telemetry;
pub mod user;
pub mod fanta_urls;

use anyhow::{Context as _, Result, anyhow};
use async_tungstenite::tungstenite::{
    client::IntoClientRequest,
    error::Error as WebsocketError,
    http::{HeaderValue, Request, StatusCode},
};
use clock::SystemClock;
use cloud_api_client::LlmApiToken;
use cloud_api_client::websocket_protocol::MessageToClient;
use cloud_api_client::{ClientApiError, CloudApiClient};
use cloud_api_types::OrganizationId;
use credentials_provider::CredentialsProvider;
use feature_flags::FeatureFlagAppExt as _;
use futures::{
    AsyncReadExt, FutureExt, SinkExt, Stream, StreamExt, TryFutureExt as _, TryStreamExt,
    channel::{mpsc, oneshot},
    future::BoxFuture,
    stream::BoxStream,
};
use gpui::{App, AsyncApp, Entity, Global, SharedString, Task, TaskExt, WeakEntity, actions};
use http_client::{HttpClient, HttpClientWithUrl, http, read_proxy_from_env};
use parking_lot::{Mutex, RwLock};
use postage::watch;
use proxy::connect_proxy_stream;
use rand::prelude::*;
use release_channel::{AppVersion, ReleaseChannel};
use rpc::proto::{AnyTypedEnvelope, EnvelopedMessage, PeerId, RequestMessage};
use serde::{Deserialize, Serialize};
use settings::{RegisterSetting, Settings, SettingsContent};
use std::{
    any::TypeId,
    convert::TryFrom,
    future::Future,
    marker::PhantomData,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use std::{cmp, pin::Pin};
use telemetry::Telemetry;
use thiserror::Error;
use tokio::net::TcpStream;
use url::Url;
use util::{ConnectionResult, ResultExt};

pub use llm_token::*;
pub use rpc::*;
pub use telemetry_events::Event;
pub use user::*;

static FANTA_SERVER_URL: LazyLock<Option<String>> =
    LazyLock::new(|| std::env::var("FANTA_SERVER_URL").ok());
static FANTA_RPC_URL: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("FANTA_RPC_URL").ok());

pub static IMPERSONATE_LOGIN: LazyLock<Option<String>> = LazyLock::new(|| {
    std::env::var("FANTA_IMPERSONATE")
        .ok()
        .and_then(|s| if s.is_empty() { None } else { Some(s) })
});

pub static USE_WEB_LOGIN: LazyLock<bool> = LazyLock::new(|| std::env::var("FANTA_WEB_LOGIN").is_ok());

pub static ADMIN_API_TOKEN: LazyLock<Option<String>> = LazyLock::new(|| {
    std::env::var("FANTA_ADMIN_API_TOKEN")
        .ok()
        .and_then(|s| if s.is_empty() { None } else { Some(s) })
});

pub static FANTA_APP_PATH: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| std::env::var("FANTA_APP_PATH").ok().map(PathBuf::from));

pub static FANTA_ALWAYS_ACTIVE: LazyLock<bool> =
    LazyLock::new(|| std::env::var("FANTA_ALWAYS_ACTIVE").is_ok_and(|e| !e.is_empty()));

pub const INITIAL_RECONNECTION_DELAY: Duration = Duration::from_millis(500);
pub const MAX_RECONNECTION_DELAY: Duration = Duration::from_secs(30);
pub const CONNECTION_TIMEOUT: Duration = Duration::from_secs(20);

actions!(
    client,
    [
        /// Signs in to Fanta account.
        SignIn,
        /// Signs out of Fanta account.
        SignOut,
        /// Reconnects to the collaboration server.
        Reconnect
    ]
);

#[derive(Deserialize, RegisterSetting)]
pub struct ClientSettings {
    pub server_url: String,
    pub cloud_updates_enabled: bool,
    /// Overrides the key used to store credentials in the system keychain.
    /// Defaults to `server_url` when unset.
    ///
    /// Useful when running multiple Fanta instances side by side without them
    /// overwriting each other's keychain entries.
    ///
    /// Note: changing this after signing in will require signing in again, as
    /// existing credentials are stored under the old key.
    pub credentials_url: Option<String>,
}

impl Settings for ClientSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        if let Some(server_url) = &*FANTA_SERVER_URL {
            return Self {
                server_url: server_url.clone(),
                cloud_updates_enabled: content.cloud_updates_enabled.unwrap_or(true),
                credentials_url: content.credentials_url.clone(),
            };
        }
        Self {
            server_url: content.server_url.clone().unwrap(),
            cloud_updates_enabled: content.cloud_updates_enabled.unwrap_or(true),
            credentials_url: content.credentials_url.clone(),
        }
    }
}

#[derive(Deserialize, Default, RegisterSetting)]
pub struct ProxySettings {
    pub proxy: Option<String>,
}

impl ProxySettings {
    pub fn proxy_url(&self) -> Option<Url> {
        self.proxy
            .as_deref()
            .map(str::trim)
            .filter(|input| !input.is_empty())
            .and_then(|input| {
                input
                    .parse::<Url>()
                    .inspect_err(|e| log::error!("Error parsing proxy settings: {}", e))
                    .ok()
            })
            .or_else(read_proxy_from_env)
    }
}

impl Settings for ProxySettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        Self {
            proxy: content
                .proxy
                .as_deref()
                .map(str::trim)
                .filter(|proxy| !proxy.is_empty())
                .map(ToOwned::to_owned),
        }
    }
}

pub fn init(client: &Arc<Client>, cx: &mut App) {
    let client = Arc::downgrade(client);
    cx.on_action({
        let client = client.clone();
        move |_: &SignIn, cx| {
            if let Some(client) = client.upgrade() {
                client.sign_in_and_report("command", false, cx);
            }
        }
    })
    .on_action({
        let client = client.clone();
        move |_: &SignOut, cx| {
            if let Some(client) = client.upgrade() {
                cx.spawn(async move |cx| {
                    client.sign_out(cx).await;
                })
                .detach();
            }
        }
    })
    .on_action({
        let client = client;
        move |_: &Reconnect, cx| {
            if let Some(client) = client.upgrade() {
                cx.spawn(async move |cx| {
                    client.reconnect(cx);
                })
                .detach();
            }
        }
    });
}

pub type MessageToClientHandler = Box<dyn Fn(&MessageToClient, &mut App) + Send + Sync + 'static>;

struct GlobalClient(Arc<Client>);

impl Global for GlobalClient {}

pub struct Client {
    id: AtomicU64,
    peer: Arc<Peer>,
    http: Arc<HttpClientWithUrl>,
    cloud_client: Arc<CloudApiClient>,
    telemetry: Arc<Telemetry>,
    credentials_provider: ClientCredentialsProvider,
    state: RwLock<ClientState>,
    handler_set: Mutex<ProtoMessageHandlerSet>,
    message_to_client_handlers: Mutex<Vec<MessageToClientHandler>>,
    sign_out_tx: Mutex<Option<mpsc::UnboundedSender<()>>>,

    #[allow(clippy::type_complexity)]
    #[cfg(any(test, feature = "test-support"))]
    authenticate:
        RwLock<Option<Box<dyn 'static + Send + Sync + Fn(&AsyncApp) -> Task<Result<Credentials>>>>>,

    #[allow(clippy::type_complexity)]
    #[cfg(any(test, feature = "test-support"))]
    establish_connection: RwLock<
        Option<
            Box<
                dyn 'static
                    + Send
                    + Sync
                    + Fn(
                        &Credentials,
                        &AsyncApp,
                    ) -> Task<Result<Connection, EstablishConnectionError>>,
            >,
        >,
    >,

    #[cfg(any(test, feature = "test-support"))]
    rpc_url: RwLock<Option<Url>>,
}

/// A browser sign-in that ended because the status changed, for example through [`Client::cancel_sign_in`].
#[derive(Error, Debug)]
#[error("Sign-in was canceled.")]
pub struct SignInCanceled;

/// A sign-in that waited for another attempt which ended without signing in; that attempt reports why.
#[derive(Error, Debug)]
#[error("Sign-in did not complete.")]
pub struct SignInEndedElsewhere;

fn sign_in_phase(result: &Result<()>) -> &'static str {
    match result {
        Ok(()) => "completed",
        Err(error)
            if error.downcast_ref::<SignInCanceled>().is_some()
                || error.downcast_ref::<SignInEndedElsewhere>().is_some() =>
        {
            "canceled"
        }
        Err(_) => "failed",
    }
}

#[derive(Error, Debug)]
pub enum EstablishConnectionError {
    #[error("upgrade required")]
    UpgradeRequired,
    #[error("unauthorized")]
    Unauthorized,
    #[error("{0}")]
    Other(#[from] anyhow::Error),
    #[error("{0}")]
    InvalidHeaderValue(#[from] async_tungstenite::tungstenite::http::header::InvalidHeaderValue),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Websocket(#[from] async_tungstenite::tungstenite::http::Error),
}

impl From<WebsocketError> for EstablishConnectionError {
    fn from(error: WebsocketError) -> Self {
        if let WebsocketError::Http(response) = &error {
            match response.status() {
                StatusCode::UNAUTHORIZED => return EstablishConnectionError::Unauthorized,
                StatusCode::UPGRADE_REQUIRED => return EstablishConnectionError::UpgradeRequired,
                _ => {}
            }
        }
        EstablishConnectionError::Other(error.into())
    }
}

impl EstablishConnectionError {
    pub fn other(error: impl Into<anyhow::Error> + Send + Sync) -> Self {
        Self::Other(error.into())
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Status {
    SignedOut,
    UpgradeRequired,
    Authenticating,
    Authenticated,
    AuthenticationError,
    Connecting,
    ConnectionError,
    Connected {
        peer_id: PeerId,
        connection_id: ConnectionId,
    },
    ConnectionLost,
    Reauthenticating,
    Reauthenticated,
    Reconnecting,
    ReconnectionError {
        next_reconnection: Instant,
    },
}

impl Status {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    pub fn was_connected(&self) -> bool {
        matches!(
            self,
            Self::ConnectionLost
                | Self::Reauthenticating
                | Self::Reauthenticated
                | Self::Reconnecting
        )
    }

    /// Returns whether the client is currently connected or was connected at some point.
    pub fn is_or_was_connected(&self) -> bool {
        self.is_connected() || self.was_connected()
    }

    pub fn is_signing_in(&self) -> bool {
        matches!(
            self,
            Self::Authenticating | Self::Reauthenticating | Self::Connecting | Self::Reconnecting
        )
    }

    pub fn is_signed_out(&self) -> bool {
        matches!(self, Self::SignedOut | Self::UpgradeRequired)
    }
}

struct ClientState {
    credentials: Option<Credentials>,
    stored_credentials: Option<Credentials>,
    status: (watch::Sender<Status>, watch::Receiver<Status>),
    /// Bumped each time the cloud websocket finishes its handshake. Starts at `0` so
    /// subscribers can distinguish "no connection yet" from a real reconnect.
    cloud_connection_id: (watch::Sender<u64>, watch::Receiver<u64>),
    account_notice: (
        watch::Sender<Option<SharedString>>,
        watch::Receiver<Option<SharedString>>,
    ),
    waiting_for_browser: bool,
    _reconnect_task: Option<Task<()>>,
    _cloud_connection_task: Option<Task<()>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Credentials {
    pub user_id: u64,
    pub access_token: String,
}

impl Credentials {
    pub fn authorization_header(&self) -> String {
        format!("{} {}", self.user_id, self.access_token)
    }
}

pub struct ClientCredentialsProvider {
    provider: Arc<dyn CredentialsProvider>,
}

impl ClientCredentialsProvider {
    pub fn new(cx: &App) -> Self {
        Self {
            provider: fanta_credentials_provider::global(cx),
        }
    }

    fn server_url(&self, cx: &AsyncApp) -> Result<String> {
        Ok(cx.update(|cx| ClientSettings::get_global(cx).server_url.clone()))
    }

    /// Returns the key used for credential storage in the system keychain.
    fn credentials_url(&self, cx: &AsyncApp) -> Result<String> {
        let from_settings = cx.update(|cx| ClientSettings::get_global(cx).credentials_url.clone());
        if let Some(credentials_url) = from_settings {
            return Ok(credentials_url);
        }
        let server_url = self.server_url(cx)?;
        #[cfg(feature = "mac_app_store")]
        {
            // App Store and local builds have different Keychain access identities.
            return Ok(format!("{server_url}/mac-app-store"));
        }
        #[cfg(not(feature = "mac_app_store"))]
        Ok(server_url)
    }

    /// Reads the credentials from the provider.
    fn read_credentials<'a>(
        &'a self,
        cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Option<Credentials>> + 'a>> {
        async move {
            if IMPERSONATE_LOGIN.is_some() {
                return None;
            }

            let credentials_url = self.credentials_url(cx).ok()?;
            let (user_id, access_token) = self
                .provider
                .read_credentials(&credentials_url, cx)
                .await
                .log_err()
                .flatten()?;

            Some(Credentials {
                user_id: user_id.parse().ok()?,
                access_token: String::from_utf8(access_token).ok()?,
            })
        }
        .boxed_local()
    }

    /// Writes the credentials to the provider.
    fn write_credentials<'a>(
        &'a self,
        user_id: u64,
        access_token: String,
        cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        async move {
            let credentials_url = self.credentials_url(cx)?;
            self.provider
                .write_credentials(
                    &credentials_url,
                    &user_id.to_string(),
                    access_token.as_bytes(),
                    cx,
                )
                .await
        }
        .boxed_local()
    }

    /// Deletes the credentials from the provider.
    fn delete_credentials<'a>(
        &'a self,
        cx: &'a AsyncApp,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
        async move {
            let credentials_url = self.credentials_url(cx)?;
            self.provider.delete_credentials(&credentials_url, cx).await
        }
        .boxed_local()
    }
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            credentials: None,
            stored_credentials: None,
            status: watch::channel_with(Status::SignedOut),
            cloud_connection_id: watch::channel_with(0),
            account_notice: watch::channel(),
            waiting_for_browser: false,
            _reconnect_task: None,
            _cloud_connection_task: None,
        }
    }
}

pub enum Subscription {
    Entity {
        client: Weak<Client>,
        id: (TypeId, u64),
    },
    Message {
        client: Weak<Client>,
        id: TypeId,
    },
}

impl Drop for Subscription {
    fn drop(&mut self) {
        match self {
            Subscription::Entity { client, id } => {
                if let Some(client) = client.upgrade() {
                    let mut state = client.handler_set.lock();
                    let _ = state.entities_by_type_and_remote_id.remove(id);
                }
            }
            Subscription::Message { client, id } => {
                if let Some(client) = client.upgrade() {
                    let mut state = client.handler_set.lock();
                    let _ = state.entity_types_by_message_type.remove(id);
                    let _ = state.message_handlers.remove(id);
                }
            }
        }
    }
}

pub struct PendingEntitySubscription<T: 'static> {
    client: Arc<Client>,
    remote_id: u64,
    _entity_type: PhantomData<T>,
    consumed: bool,
}

impl<T: 'static> PendingEntitySubscription<T> {
    pub fn set_entity(mut self, entity: &Entity<T>, cx: &AsyncApp) -> Subscription {
        self.consumed = true;
        let mut handlers = self.client.handler_set.lock();
        let id = (TypeId::of::<T>(), self.remote_id);
        let Some(EntityMessageSubscriber::Pending(messages)) =
            handlers.entities_by_type_and_remote_id.remove(&id)
        else {
            unreachable!()
        };

        handlers.entities_by_type_and_remote_id.insert(
            id,
            EntityMessageSubscriber::Entity {
                handle: entity.downgrade().into(),
            },
        );
        drop(handlers);
        for message in messages {
            let client_id = self.client.id();
            let type_name = message.payload_type_name();
            let sender_id = message.original_sender_id();
            log::debug!(
                "handling queued rpc message. client_id:{}, sender_id:{:?}, type:{}",
                client_id,
                sender_id,
                type_name
            );
            self.client.handle_message(message, cx);
        }
        Subscription::Entity {
            client: Arc::downgrade(&self.client),
            id,
        }
    }
}

impl<T: 'static> Drop for PendingEntitySubscription<T> {
    fn drop(&mut self) {
        if !self.consumed {
            let mut state = self.client.handler_set.lock();
            if let Some(EntityMessageSubscriber::Pending(messages)) = state
                .entities_by_type_and_remote_id
                .remove(&(TypeId::of::<T>(), self.remote_id))
            {
                for message in messages {
                    log::info!("unhandled message {}", message.payload_type_name());
                }
            }
        }
    }
}

#[derive(Copy, Clone, Deserialize, Debug, RegisterSetting)]
pub struct TelemetrySettings {
    pub diagnostics: bool,
    pub metrics: bool,
    pub anthropic_retention: bool,
}

impl settings::Settings for TelemetrySettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let telemetry = content.telemetry.as_ref().unwrap();
        Self {
            diagnostics: telemetry.diagnostics.unwrap(),
            metrics: telemetry.metrics.unwrap(),
            anthropic_retention: telemetry.anthropic_retention.unwrap(),
        }
    }
}

impl Client {
    pub fn new(
        clock: Arc<dyn SystemClock>,
        http: Arc<HttpClientWithUrl>,
        cx: &mut App,
    ) -> Arc<Self> {
        Arc::new(Self {
            id: AtomicU64::new(0),
            peer: Peer::new(0),
            telemetry: Telemetry::new(clock, http.clone(), cx),
            cloud_client: Arc::new(CloudApiClient::new(http.clone())),
            http,
            credentials_provider: ClientCredentialsProvider::new(cx),
            state: Default::default(),
            handler_set: Default::default(),
            message_to_client_handlers: Mutex::new(Vec::new()),
            sign_out_tx: Mutex::new(None),

            #[cfg(any(test, feature = "test-support"))]
            authenticate: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            establish_connection: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            rpc_url: RwLock::default(),
        })
    }

    pub fn production(cx: &mut App) -> Arc<Self> {
        let clock = Arc::new(clock::RealSystemClock);
        let http = Arc::new(HttpClientWithUrl::new_url(
            cx.http_client(),
            &ClientSettings::get_global(cx).server_url,
            cx.http_client().proxy().cloned(),
        ));
        Self::new(clock, http, cx)
    }

    pub fn id(&self) -> u64 {
        self.id.load(Ordering::SeqCst)
    }

    pub fn http_client(&self) -> Arc<HttpClientWithUrl> {
        self.http.clone()
    }

    pub fn credentials_provider(&self) -> Arc<dyn CredentialsProvider> {
        self.credentials_provider.provider.clone()
    }

    pub fn cloud_client(&self) -> Arc<CloudApiClient> {
        self.cloud_client.clone()
    }

    pub fn set_id(&self, id: u64) -> &Self {
        self.id.store(id, Ordering::SeqCst);
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn teardown(&self) {
        let mut state = self.state.write();
        state._reconnect_task.take();
        state._cloud_connection_task.take();
        self.handler_set.lock().clear();
        self.peer.teardown();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn override_authenticate<F>(&self, authenticate: F) -> &Self
    where
        F: 'static + Send + Sync + Fn(&AsyncApp) -> Task<Result<Credentials>>,
    {
        *self.authenticate.write() = Some(Box::new(authenticate));
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn override_establish_connection<F>(&self, connect: F) -> &Self
    where
        F: 'static
            + Send
            + Sync
            + Fn(&Credentials, &AsyncApp) -> Task<Result<Connection, EstablishConnectionError>>,
    {
        *self.establish_connection.write() = Some(Box::new(connect));
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn override_rpc_url(&self, url: Url) -> &Self {
        *self.rpc_url.write() = Some(url);
        self
    }

    pub fn global(cx: &App) -> Arc<Self> {
        cx.global::<GlobalClient>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Arc<Self>> {
        cx.try_global::<GlobalClient>()
            .map(|client| client.0.clone())
    }

    pub fn set_global(client: Arc<Client>, cx: &mut App) {
        cx.set_global(GlobalClient(client))
    }

    pub fn user_id(&self) -> Option<u64> {
        self.state
            .read()
            .credentials
            .as_ref()
            .map(|credentials| credentials.user_id)
    }

    pub fn peer_id(&self) -> Option<PeerId> {
        if let Status::Connected { peer_id, .. } = &*self.status().borrow() {
            Some(*peer_id)
        } else {
            None
        }
    }

    pub fn status(&self) -> watch::Receiver<Status> {
        self.state.read().status.1.clone()
    }

    /// Watches successful cloud websocket reconnections.
    ///
    /// The value is bumped each time the websocket handshake completes. The
    /// initial `0` means no reconnection yet.
    pub fn cloud_connection_id(&self) -> watch::Receiver<u64> {
        self.state.read().cloud_connection_id.1.clone()
    }

    /// Account messages for the app to show, such as a sign-in that could not be saved.
    pub fn account_notices(&self) -> watch::Receiver<Option<SharedString>> {
        self.state.read().account_notice.1.clone()
    }

    pub fn notify_account(&self, message: impl Into<SharedString>) {
        let message = message.into();
        log::warn!("account notice: {message}");
        *self.state.write().account_notice.0.borrow_mut() = Some(message);
    }

    /// Ends a session whose account could not be loaded, keeping the saved sign-in so Sign In can retry it.
    pub fn abandon_session(self: &Arc<Self>, message: impl Into<SharedString>, cx: &AsyncApp) {
        self.state.write().credentials = None;
        self.cloud_client.clear_credentials();
        self.peer.teardown();
        self.set_status(Status::AuthenticationError, cx);
        self.notify_account(message);
    }

    /// Signs in from a control that has no place to show an error: failures become account notices.
    pub fn sign_in_and_report(
        self: &Arc<Self>,
        source: &'static str,
        try_provider: bool,
        cx: &mut App,
    ) {
        let client = self.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = client.sign_in_from(source, try_provider, cx).await
                && error.downcast_ref::<SignInCanceled>().is_none()
                && error.downcast_ref::<SignInEndedElsewhere>().is_none()
            {
                log::error!("sign-in failed: {error:#}");
                let message = error.to_string();
                let full_stop = if message.ends_with('.') { "" } else { "." };
                client.notify_account(format!("Could not sign in: {message}{full_stop}"));
            }
        })
        .detach();
    }

    /// Whether a sign-in is waiting for the browser, the only step [`Client::cancel_sign_in`] can stop.
    pub fn is_waiting_for_browser(&self) -> bool {
        self.state.read().waiting_for_browser
    }

    /// Ends a sign-in that is still waiting for the browser; other steps cannot be stopped.
    pub fn cancel_sign_in(self: &Arc<Self>, cx: &AsyncApp) {
        if self.is_waiting_for_browser() {
            self.set_status(Status::SignedOut, cx);
        }
    }

    fn set_status(self: &Arc<Self>, status: Status, cx: &AsyncApp) {
        log::info!("set status on client {}: {:?}", self.id(), status);
        let mut state = self.state.write();
        *state.status.0.borrow_mut() = status;

        match status {
            Status::Connected { .. } => {
                state._reconnect_task = None;
            }
            Status::ConnectionLost => {
                let client = self.clone();
                state._reconnect_task = Some(cx.spawn(async move |cx| {
                    #[cfg(any(test, feature = "test-support"))]
                    let mut rng = StdRng::seed_from_u64(0);
                    #[cfg(not(any(test, feature = "test-support")))]
                    let mut rng = StdRng::from_os_rng();

                    let mut delay = INITIAL_RECONNECTION_DELAY;
                    loop {
                        match client.connect(true, cx).await {
                            ConnectionResult::Timeout => {
                                log::error!("client connect attempt timed out")
                            }
                            ConnectionResult::ConnectionReset => {
                                log::error!("client connect attempt reset")
                            }
                            ConnectionResult::Result(r) => {
                                if let Err(error) = r {
                                    log::error!("failed to connect: {error}");
                                } else {
                                    break;
                                }
                            }
                        }

                        if matches!(
                            *client.status().borrow(),
                            Status::AuthenticationError | Status::ConnectionError
                        ) {
                            client.set_status(
                                Status::ReconnectionError {
                                    next_reconnection: Instant::now() + delay,
                                },
                                cx,
                            );
                            let jitter = Duration::from_millis(
                                rng.random_range(0..delay.as_millis() as u64),
                            );
                            cx.background_executor().timer(delay + jitter).await;
                            delay = cmp::min(delay * 2, MAX_RECONNECTION_DELAY);
                        } else {
                            break;
                        }
                    }
                }));
            }
            Status::SignedOut | Status::UpgradeRequired => {
                self.telemetry.set_authenticated_user_info(None, false);
                state._reconnect_task.take();
                state._cloud_connection_task.take();
            }
            _ => {}
        }
    }

    pub fn subscribe_to_entity<T>(
        self: &Arc<Self>,
        remote_id: u64,
    ) -> Result<PendingEntitySubscription<T>>
    where
        T: 'static,
    {
        let id = (TypeId::of::<T>(), remote_id);

        let mut state = self.handler_set.lock();
        anyhow::ensure!(
            !state.entities_by_type_and_remote_id.contains_key(&id),
            "already subscribed to entity"
        );

        state
            .entities_by_type_and_remote_id
            .insert(id, EntityMessageSubscriber::Pending(Default::default()));

        Ok(PendingEntitySubscription {
            client: self.clone(),
            remote_id,
            consumed: false,
            _entity_type: PhantomData,
        })
    }

    #[track_caller]
    pub fn add_message_handler<M, E, H, F>(
        self: &Arc<Self>,
        entity: WeakEntity<E>,
        handler: H,
    ) -> Subscription
    where
        M: EnvelopedMessage,
        E: 'static,
        H: 'static + Sync + Fn(Entity<E>, TypedEnvelope<M>, AsyncApp) -> F + Send + Sync,
        F: 'static + Future<Output = Result<()>>,
    {
        self.add_message_handler_impl(entity, move |entity, message, _, cx| {
            handler(entity, message, cx)
        })
    }

    fn add_message_handler_impl<M, E, H, F>(
        self: &Arc<Self>,
        entity: WeakEntity<E>,
        handler: H,
    ) -> Subscription
    where
        M: EnvelopedMessage,
        E: 'static,
        H: 'static
            + Sync
            + Fn(Entity<E>, TypedEnvelope<M>, AnyProtoClient, AsyncApp) -> F
            + Send
            + Sync,
        F: 'static + Future<Output = Result<()>>,
    {
        let message_type_id = TypeId::of::<M>();
        let mut state = self.handler_set.lock();
        state
            .entities_by_message_type
            .insert(message_type_id, entity.into());

        let prev_handler = state.message_handlers.insert(
            message_type_id,
            Arc::new(move |subscriber, envelope, client, cx| {
                let subscriber = subscriber.downcast::<E>().unwrap();
                let envelope = envelope.into_any().downcast::<TypedEnvelope<M>>().unwrap();
                handler(subscriber, *envelope, client, cx).boxed_local()
            }),
        );
        if prev_handler.is_some() {
            let location = std::panic::Location::caller();
            panic!(
                "{}:{} registered handler for the same message {} twice",
                location.file(),
                location.line(),
                std::any::type_name::<M>()
            );
        }

        Subscription::Message {
            client: Arc::downgrade(self),
            id: message_type_id,
        }
    }

    pub fn add_request_handler<M, E, H, F>(
        self: &Arc<Self>,
        entity: WeakEntity<E>,
        handler: H,
    ) -> Subscription
    where
        M: RequestMessage,
        E: 'static,
        H: 'static + Sync + Fn(Entity<E>, TypedEnvelope<M>, AsyncApp) -> F + Send + Sync,
        F: 'static + Future<Output = Result<M::Response>>,
    {
        self.add_message_handler_impl(entity, move |handle, envelope, this, cx| {
            Self::respond_to_request(envelope.receipt(), handler(handle, envelope, cx), this)
        })
    }

    async fn respond_to_request<T: RequestMessage, F: Future<Output = Result<T::Response>>>(
        receipt: Receipt<T>,
        response: F,
        client: AnyProtoClient,
    ) -> Result<()> {
        match response.await {
            Ok(response) => {
                client.send_response(receipt.message_id, response)?;
                Ok(())
            }
            Err(error) => {
                client.send_response(receipt.message_id, error.to_proto())?;
                Err(error)
            }
        }
    }

    pub async fn has_credentials(&self, cx: &AsyncApp) -> bool {
        let credentials = self.credentials_provider.read_credentials(cx).await;
        let has_credentials = credentials.is_some();
        self.state.write().stored_credentials = credentials;
        has_credentials
    }

    pub fn account_access_token(&self) -> Option<Arc<str>> {
        self.state
            .read()
            .credentials
            .as_ref()
            .map(|credentials| Arc::from(credentials.access_token.as_str()))
    }

    pub async fn sign_in(
        self: &Arc<Self>,
        try_provider: bool,
        cx: &AsyncApp,
    ) -> Result<Credentials> {
        let is_reauthenticating = if self.status().borrow().is_signed_out() {
            self.set_status(Status::Authenticating, cx);
            false
        } else {
            self.set_status(Status::Reauthenticating, cx);
            true
        };

        let mut credentials = None;

        let old_credentials = self.state.read().credentials.clone();
        if let Some(old_credentials) = old_credentials
            && self.validate_credentials(&old_credentials, cx).await?
        {
            credentials = Some(old_credentials);
        }

        let stored_credentials = if try_provider && credentials.is_none() {
            let preloaded_credentials = { self.state.write().stored_credentials.take() };
            match preloaded_credentials {
                Some(credentials) => Some(credentials),
                None => self.credentials_provider.read_credentials(cx).await,
            }
        } else {
            None
        };
        if let Some(stored_credentials) = stored_credentials {
            if self.validate_credentials(&stored_credentials, cx).await? {
                credentials = Some(stored_credentials);
            } else {
                self.credentials_provider
                    .delete_credentials(cx)
                    .await
                    .log_err();
            }
        }

        if credentials.is_none() {
            // A dropped attempt would otherwise leave the status on Authenticating with nobody to finish it.
            let sign_out_if_dropped = util::defer({
                let client = self.clone();
                let cx = cx.clone();
                move || {
                    client.state.write().waiting_for_browser = false;
                    client.set_status(Status::SignedOut, &cx)
                }
            });
            self.state.write().waiting_for_browser = true;
            // Re-announce the status so views redraw and offer to cancel the browser wait.
            let status = *self.status().borrow();
            self.set_status(status, cx);
            let mut status_rx = self.status();
            let _ = status_rx.next().await;
            let authenticate = futures::select_biased! {
                authenticate = self.authenticate(cx).fuse() => Some(authenticate),
                _ = status_rx.next().fuse() => None,
            };
            self.state.write().waiting_for_browser = false;
            sign_out_if_dropped.abort();
            match authenticate {
                Some(Ok(creds)) => {
                    if IMPERSONATE_LOGIN.is_none()
                        && let Err(error) = self
                            .credentials_provider
                            .write_credentials(creds.user_id, creds.access_token.clone(), cx)
                            .await
                    {
                        log::error!("failed to save credentials: {error:#}");
                        self.notify_account(
                            "Could not save your sign-in to the system keychain, so you will need to sign in again the next time Fanta opens.",
                        );
                    }
                    credentials = Some(creds);
                }
                Some(Err(err)) => {
                    self.set_status(Status::AuthenticationError, cx);
                    return Err(err);
                }
                None => return Err(SignInCanceled.into()),
            }
        }

        let credentials = credentials.unwrap();
        self.set_id(credentials.user_id);
        self.cloud_client
            .set_credentials(credentials.user_id as u32, credentials.access_token.clone());
        self.state.write().credentials = Some(credentials.clone());
        self.set_status(
            if is_reauthenticating {
                Status::Reauthenticated
            } else {
                Status::Authenticated
            },
            cx,
        );

        Ok(credentials)
    }

    async fn validate_credentials(
        self: &Arc<Self>,
        credentials: &Credentials,
        cx: &AsyncApp,
    ) -> Result<bool> {
        match self
            .cloud_client
            .validate_credentials(credentials.user_id as u32, &credentials.access_token)
            .await
        {
            Ok(valid) => Ok(valid),
            Err(err) => {
                self.set_status(Status::AuthenticationError, cx);
                Err(err.context("failed to validate credentials"))
            }
        }
    }

    /// Maintains a WebSocket connection with Cloud for receiving updates from the server.
    ///
    /// The connection is re-established with exponential backoff if it drops or fails to
    /// establish.
    fn connect_to_cloud(self: &Arc<Self>, cx: &AsyncApp) {
        let this = self.clone();
        let task = cx.spawn(async move |cx| {
            #[cfg(any(test, feature = "test-support"))]
            let mut rng = StdRng::seed_from_u64(0);
            #[cfg(not(any(test, feature = "test-support")))]
            let mut rng = StdRng::from_os_rng();

            let mut delay = INITIAL_RECONNECTION_DELAY;
            loop {
                match Self::run_cloud_connection(&this, cx).await {
                    Ok(()) => {
                        log::info!("cloud websocket disconnected, will reconnect");
                        delay = INITIAL_RECONNECTION_DELAY;
                    }
                    Err(err) => {
                        log::warn!(
                            "cloud websocket connect failed: {err:#}; retrying in {delay:?}"
                        );
                    }
                }

                let jitter = Duration::from_millis(rng.random_range(0..delay.as_millis() as u64));
                cx.background_executor().timer(delay + jitter).await;
                delay = cmp::min(delay * 2, MAX_RECONNECTION_DELAY);
            }
        });
        self.state.write()._cloud_connection_task = Some(task);
    }

    /// Runs a single attempt of the cloud websocket connection, returning once the connection
    /// closes (cleanly or otherwise) or fails to establish.
    async fn run_cloud_connection(self: &Arc<Self>, cx: &mut AsyncApp) -> Result<()> {
        let connect_task = cx.update({
            let cloud_client = self.cloud_client.clone();
            move |cx| cloud_client.connect(cx)
        })?;
        let connection = connect_task.await?;

        let (mut messages, _cloud_io_task) = cx.update(|cx| connection.spawn(cx));

        {
            let mut state = self.state.write();
            let mut cloud_connection_id = state.cloud_connection_id.0.borrow_mut();
            *cloud_connection_id = cloud_connection_id.saturating_add(1);
        }

        while let Some(message) = messages.next().await {
            if let Some(message) = message.log_err() {
                self.handle_message_to_client(message, cx);
            }
        }

        Ok(())
    }

    /// Signs in for the control named by `source`, a fixed identifier, and records the attempt
    /// as the `sign_in` workflow.
    pub async fn sign_in_from(
        self: &Arc<Self>,
        source: &'static str,
        try_provider: bool,
        cx: &AsyncApp,
    ) -> Result<()> {
        // An attempt that finds the account connected, or joins a pending one, is not a new sign-in.
        let recorded = self.account_access_token().is_none()
            && !matches!(
                *self.status().borrow(),
                Status::Authenticating | Status::Reauthenticating
            );
        let started = Instant::now();
        if recorded {
            ::telemetry::event!(
                "Fanta Workflow",
                workflow = "sign_in",
                source,
                phase = "started"
            );
        }
        let result = self.sign_in_with_optional_connect(try_provider, cx).await;
        if recorded {
            ::telemetry::event!(
                "Fanta Workflow",
                workflow = "sign_in",
                source,
                phase = sign_in_phase(&result),
                duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            );
        }
        result
    }

    /// Performs a sign-in and also (optionally) connects to Collab.
    ///
    /// Only Fanta staff automatically connect to Collab.
    pub async fn sign_in_with_optional_connect(
        self: &Arc<Self>,
        try_provider: bool,
        cx: &AsyncApp,
    ) -> Result<()> {
        // Don't try to sign in again if we're already connected to Collab, as it will temporarily disconnect us.
        if self.status().borrow().is_connected() {
            return Ok(());
        }

        // Starting another attempt would cancel the pending one and open a second browser tab.
        let pending = matches!(
            *self.status().borrow(),
            Status::Authenticating | Status::Reauthenticating
        ) && self.account_access_token().is_none();
        if pending {
            let mut status = self.status();
            while let Some(status) = status.next().await {
                if !matches!(status, Status::Authenticating | Status::Reauthenticating) {
                    break;
                }
            }
            if self.account_access_token().is_some() {
                return Ok(());
            }
            return Err(SignInEndedElsewhere.into());
        }

        let (is_staff_tx, is_staff_rx) = oneshot::channel::<bool>();
        let mut is_staff_tx = Some(is_staff_tx);
        cx.update(|cx| {
            cx.on_flags_ready(move |state, _cx| {
                if let Some(is_staff_tx) = is_staff_tx.take() {
                    is_staff_tx.send(state.is_staff).log_err();
                }
            })
            .detach();
        });

        let credentials = self.sign_in(try_provider, cx).await?;

        let cloud_updates_enabled =
            cx.update(|cx| ClientSettings::get_global(cx).cloud_updates_enabled);
        if cloud_updates_enabled {
            self.connect_to_cloud(cx);
        }

        cx.update(move |cx| {
            cx.spawn({
                let client = self.clone();
                async move |cx| {
                    let is_staff = is_staff_rx.await?;
                    if is_staff {
                        match client.connect_with_credentials(credentials, cx).await {
                            ConnectionResult::Timeout => Err(anyhow!("connection timed out")),
                            ConnectionResult::ConnectionReset => Err(anyhow!("connection reset")),
                            ConnectionResult::Result(result) => {
                                result.context("client auth and connect")
                            }
                        }
                    } else {
                        Ok(())
                    }
                }
            })
            .detach_and_log_err(cx);
        });

        Ok(())
    }

    pub async fn connect(
        self: &Arc<Self>,
        try_provider: bool,
        cx: &AsyncApp,
    ) -> ConnectionResult<()> {
        let was_disconnected = match *self.status().borrow() {
            Status::SignedOut | Status::Authenticated => true,
            Status::ConnectionError
            | Status::ConnectionLost
            | Status::Authenticating
            | Status::AuthenticationError
            | Status::Reauthenticating
            | Status::Reauthenticated
            | Status::ReconnectionError { .. } => false,
            Status::Connected { .. } | Status::Connecting | Status::Reconnecting => {
                return ConnectionResult::Result(Ok(()));
            }
            Status::UpgradeRequired => {
                return ConnectionResult::Result(
                    Err(EstablishConnectionError::UpgradeRequired)
                        .context("client auth and connect"),
                );
            }
        };
        let credentials = match self.sign_in(try_provider, cx).await {
            Ok(credentials) => credentials,
            Err(err) => return ConnectionResult::Result(Err(err)),
        };

        if was_disconnected {
            self.set_status(Status::Connecting, cx);
        } else {
            self.set_status(Status::Reconnecting, cx);
        }

        self.connect_with_credentials(credentials, cx).await
    }

    async fn connect_with_credentials(
        self: &Arc<Self>,
        credentials: Credentials,
        cx: &AsyncApp,
    ) -> ConnectionResult<()> {
        let mut timeout =
            futures::FutureExt::fuse(cx.background_executor().timer(CONNECTION_TIMEOUT));
        futures::select_biased! {
            connection = self.establish_connection(&credentials, cx).fuse() => {
                match connection {
                    Ok(conn) => {
                        futures::select_biased! {
                            result = self.set_connection(conn, cx).fuse() => {
                                match result.context("client auth and connect") {
                                    Ok(()) => ConnectionResult::Result(Ok(())),
                                    Err(err) => {
                                        self.set_status(Status::ConnectionError, cx);
                                        ConnectionResult::Result(Err(err))
                                    },
                                }
                            },
                            _ = timeout => {
                                self.set_status(Status::ConnectionError, cx);
                                ConnectionResult::Timeout
                            }
                        }
                    }
                    Err(EstablishConnectionError::Unauthorized) => {
                        self.set_status(Status::ConnectionError, cx);
                        ConnectionResult::Result(Err(EstablishConnectionError::Unauthorized).context("client auth and connect"))
                    }
                    Err(EstablishConnectionError::UpgradeRequired) => {
                        self.set_status(Status::UpgradeRequired, cx);
                        ConnectionResult::Result(Err(EstablishConnectionError::UpgradeRequired).context("client auth and connect"))
                    }
                    Err(error) => {
                        self.set_status(Status::ConnectionError, cx);
                        ConnectionResult::Result(Err(error).context("client auth and connect"))
                    }
                }
            }
            _ = &mut timeout => {
                self.set_status(Status::ConnectionError, cx);
                ConnectionResult::Timeout
            }
        }
    }

    async fn set_connection(self: &Arc<Self>, conn: Connection, cx: &AsyncApp) -> Result<()> {
        let executor = cx.background_executor();
        log::debug!("add connection to peer");
        let (connection_id, handle_io, mut incoming) = self.peer.add_connection(conn, {
            let executor = executor.clone();
            move |duration| executor.timer(duration)
        });
        let handle_io = executor.spawn(handle_io);

        let peer_id = async {
            log::debug!("waiting for server hello");
            let message = incoming.next().await.context("no hello message received")?;
            log::debug!("got server hello");
            let hello_message_type_name = message.payload_type_name().to_string();
            let hello = message
                .into_any()
                .downcast::<TypedEnvelope<proto::Hello>>()
                .map_err(|_| {
                    anyhow!(
                        "invalid hello message received: {:?}",
                        hello_message_type_name
                    )
                })?;
            let peer_id = hello.payload.peer_id.context("invalid peer id")?;
            Ok(peer_id)
        };

        let peer_id = match peer_id.await {
            Ok(peer_id) => peer_id,
            Err(error) => {
                self.peer.disconnect(connection_id);
                return Err(error);
            }
        };

        log::debug!(
            "set status to connected (connection id: {:?}, peer id: {:?})",
            connection_id,
            peer_id
        );
        self.set_status(
            Status::Connected {
                peer_id,
                connection_id,
            },
            cx,
        );

        cx.spawn({
            let this = self.clone();
            async move |cx| {
                while let Some(message) = incoming.next().await {
                    this.handle_message(message, cx);
                    // Don't starve the main thread when receiving lots of messages at once.
                    smol::future::yield_now().await;
                }
            }
        })
        .detach();

        cx.spawn({
            let this = self.clone();
            async move |cx| match handle_io.await {
                Ok(()) => {
                    if *this.status().borrow()
                        == (Status::Connected {
                            connection_id,
                            peer_id,
                        })
                    {
                        this.set_status(Status::SignedOut, cx);
                    }
                }
                Err(err) => {
                    log::error!("connection error: {:?}", err);
                    this.set_status(Status::ConnectionLost, cx);
                }
            }
        })
        .detach();

        Ok(())
    }

    fn authenticate(self: &Arc<Self>, cx: &AsyncApp) -> Task<Result<Credentials>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(callback) = self.authenticate.read().as_ref() {
            return callback(cx);
        }

        self.authenticate_with_browser(cx)
    }

    fn establish_connection(
        self: &Arc<Self>,
        credentials: &Credentials,
        cx: &AsyncApp,
    ) -> Task<Result<Connection, EstablishConnectionError>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(callback) = self.establish_connection.read().as_ref() {
            return callback(credentials, cx);
        }

        self.establish_websocket_connection(credentials, cx)
    }

    fn rpc_url(
        &self,
        http: Arc<HttpClientWithUrl>,
        release_channel: Option<ReleaseChannel>,
    ) -> impl Future<Output = Result<url::Url>> + use<> {
        #[cfg(any(test, feature = "test-support"))]
        let url_override = self.rpc_url.read().clone();

        async move {
            #[cfg(any(test, feature = "test-support"))]
            if let Some(url) = url_override {
                return Ok(url);
            }

            if let Some(url) = &*FANTA_RPC_URL {
                return Url::parse(url).context("invalid rpc url");
            }

            let mut url = http.build_url("/rpc");
            if let Some(preview_param) =
                release_channel.and_then(|channel| channel.release_query_param())
            {
                url += "?";
                url += preview_param;
            }

            let response = http.get(&url, Default::default(), false).await?;
            anyhow::ensure!(
                response.status().is_redirection(),
                "unexpected /rpc response status {}",
                response.status()
            );
            let collab_url = response
                .headers()
                .get("Location")
                .context("missing location header in /rpc response")?
                .to_str()
                .map_err(EstablishConnectionError::other)?
                .to_string();
            Url::parse(&collab_url).with_context(|| format!("parsing collab rpc url {collab_url}"))
        }
    }

    fn establish_websocket_connection(
        self: &Arc<Self>,
        credentials: &Credentials,
        cx: &AsyncApp,
    ) -> Task<Result<Connection, EstablishConnectionError>> {
        let release_channel = cx.update(|cx| ReleaseChannel::try_global(cx));
        let app_version = cx.update(|cx| AppVersion::global(cx).to_string());

        let http = self.http.clone();
        let proxy = http.proxy().cloned();
        let user_agent = http.user_agent().cloned();
        let credentials = credentials.clone();
        let rpc_url = self.rpc_url(http, release_channel);
        let system_id = self.telemetry.system_id();
        let metrics_id = self.telemetry.metrics_id();
        cx.spawn(async move |cx| {
            use HttpOrHttps::*;

            #[derive(Debug)]
            enum HttpOrHttps {
                Http,
                Https,
            }

            let mut rpc_url = rpc_url.await?;
            let url_scheme = match rpc_url.scheme() {
                "https" => Https,
                "http" => Http,
                _ => Err(anyhow!("invalid rpc url: {}", rpc_url))?,
            };

            let stream = gpui_tokio::Tokio::spawn_result(cx, {
                let rpc_url = rpc_url.clone();
                async move {
                    let rpc_host = rpc_url
                        .host_str()
                        .zip(rpc_url.port_or_known_default())
                        .context("missing host in rpc url")?;
                    Ok(match proxy {
                        Some(proxy) => connect_proxy_stream(&proxy, rpc_host).await?,
                        None => Box::new(TcpStream::connect(rpc_host).await?),
                    })
                }
            })
            .await?;

            log::info!("connected to rpc endpoint {}", rpc_url);

            rpc_url
                .set_scheme(match url_scheme {
                    Https => "wss",
                    Http => "ws",
                })
                .unwrap();

            // We call `into_client_request` to let `tungstenite` construct the WebSocket request
            // for us from the RPC URL.
            //
            // Among other things, it will generate and set a `Sec-WebSocket-Key` header for us.
            let mut request = IntoClientRequest::into_client_request(rpc_url.as_str())?;

            // We then modify the request to add our desired headers.
            let request_headers = request.headers_mut();
            request_headers.insert(
                http::header::AUTHORIZATION,
                HeaderValue::from_str(&credentials.authorization_header())?,
            );
            request_headers.insert(
                "x-fanta-protocol-version",
                HeaderValue::from_str(&rpc::PROTOCOL_VERSION.to_string())?,
            );
            request_headers.insert("x-fanta-app-version", HeaderValue::from_str(&app_version)?);
            request_headers.insert(
                "x-fanta-release-channel",
                HeaderValue::from_str(release_channel.map(|r| r.dev_name()).unwrap_or("unknown"))?,
            );
            if let Some(user_agent) = user_agent {
                request_headers.insert(http::header::USER_AGENT, user_agent);
            }
            if let Some(system_id) = system_id {
                request_headers.insert("x-fanta-system-id", HeaderValue::from_str(&system_id)?);
            }
            if let Some(metrics_id) = metrics_id {
                request_headers.insert("x-fanta-metrics-id", HeaderValue::from_str(&metrics_id)?);
            }

            let (stream, _) = async_tungstenite::tokio::client_async_tls_with_connector_and_config(
                request,
                stream,
                Some(Arc::new(http_client_tls::tls_config()).into()),
                None,
            )
            .await?;

            Ok(Connection::new(
                stream
                    .map_err(|error| anyhow!(error))
                    .sink_map_err(|error| anyhow!(error)),
            ))
        })
    }

    fn parse_browser_sign_in_callback(
        path: &str,
        private_key: &rpc::auth::PrivateKey,
    ) -> Option<Credentials> {
        #[derive(Deserialize)]
        struct CallbackParams {
            user_id: u64,
            access_token: String,
        }

        if !path.starts_with("/?") {
            return None;
        }
        let url = Url::parse(&format!("http://localhost{path}")).ok()?;
        let params: CallbackParams = serde_urlencoded::from_str(url.query()?).ok()?;
        let access_token = private_key.decrypt_string(&params.access_token).ok()?;
        if access_token.is_empty() {
            return None;
        }
        Some(Credentials {
            user_id: params.user_id,
            access_token,
        })
    }

    pub fn authenticate_with_browser(self: &Arc<Self>, cx: &AsyncApp) -> Task<Result<Credentials>> {
        let http = self.http.clone();
        let this = self.clone();
        cx.spawn(async move |cx| {
            let background = cx.background_executor().clone();
            let browser_client = this.clone();

            let (open_url_tx, open_url_rx) = oneshot::channel::<String>();
            cx.update(|cx| {
                cx.spawn(async move |cx| {
                    if let Ok(url) = open_url_rx.await {
                        cx.update(|cx| cx.open_url(&url));
                    }
                })
                .detach();
            });

            let credentials = background
                .clone()
                .spawn(async move {
                    // Generate a pair of asymmetric encryption keys. The public key will be used by the
                    // fanta server to encrypt the user's access token, so that it can'be intercepted by
                    // any other app running on the user's device.
                    let (public_key, private_key) =
                        rpc::auth::keypair().context("failed to generate keypair for auth")?;
                    let public_key = String::try_from(public_key)
                        .context("failed to serialize public key for auth")?;

                    if let Some((login, token)) =
                        IMPERSONATE_LOGIN.as_ref().zip(ADMIN_API_TOKEN.as_ref())
                    {
                        if !*USE_WEB_LOGIN {
                            log::debug!("authenticating administrator account");

                            return this
                                .authenticate_as_admin(http, login.clone(), token.clone())
                                .await;
                        }
                    }

                    // Start an HTTP server to receive the redirect from Fanta's sign-in page.
                    let server = tiny_http::Server::http("127.0.0.1:0")
                        .map_err(|e| anyhow!(e).context("failed to bind callback port"))?;
                    let port = server
                        .server_addr()
                        .to_ip()
                        .context("server not bound to a TCP address")?
                        .port();

                    #[derive(Serialize)]
                    struct NativeAppSignInQueryParams {
                        native_app_port: u16,
                        native_app_public_key: String,
                        system_id: Option<Arc<str>>,
                        choose_account: u8,
                    }

                    // Open the Fanta sign-in page in the user's browser, with query parameters that indicate
                    // that the user is signing in from a Fanta app running on the same device.
                    let url = http.build_url(&format!(
                        "/native_app_signin?{}",
                        serde_urlencoded::to_string(&NativeAppSignInQueryParams {
                            native_app_port: port,
                            native_app_public_key: public_key,
                            system_id: this.telemetry.system_id(),
                            choose_account: 1,
                        })?
                    ));

                    open_url_tx
                        .send(url)
                        .map_err(|_| anyhow!("sign-in was canceled before opening the browser"))?;

                    let post_auth_url = http.build_url("/native_app_signin_succeeded");
                    let redirect_header = tiny_http::Header::from_bytes(
                        &b"Location"[..],
                        post_auth_url.as_bytes(),
                    )
                    .map_err(|_| anyhow!("invalid sign-in completion URL"))?;
                    let mut timeout = background.timer(Duration::from_secs(10 * 60)).fuse();
                    loop {
                        // Yield between nonblocking polls so canceling sign-in drops the listener promptly.
                        futures::select_biased! {
                            _ = timeout => anyhow::bail!("Sign-in timed out after 10 minutes. Please try signing in again."),
                            _ = background.timer(Duration::from_millis(100)).fuse() => {}
                        }
                        let Some(request) = server.try_recv()? else {
                            continue;
                        };
                        let credentials = if request.method() == &tiny_http::Method::Get {
                            Self::parse_browser_sign_in_callback(request.url(), &private_key)
                        } else {
                            None
                        };
                        let Some(credentials) = credentials else {
                            request
                                .respond(tiny_http::Response::empty(400))
                                .context("failed to reject unrelated sign-in callback")
                                .log_err();
                            continue;
                        };
                        request
                            .respond(tiny_http::Response::empty(302).with_header(redirect_header))
                            .context("failed to respond to sign-in callback")
                            .log_err();
                        return Ok(credentials);
                    }
                })
                .await;

            if credentials.is_err() {
                browser_client.set_status(Status::AuthenticationError, cx);
            }
            cx.update(|cx| {
                if credentials.is_ok() {
                    cx.activate(true);
                }
                cx.refresh_windows();
            });
            credentials
        })
    }

    async fn authenticate_as_admin(
        self: &Arc<Self>,
        http: Arc<HttpClientWithUrl>,
        login: String,
        api_token: String,
    ) -> Result<Credentials> {
        #[derive(Serialize)]
        struct ImpersonateUserBody {
            github_login: String,
        }

        #[derive(Deserialize)]
        struct ImpersonateUserResponse {
            user_id: u64,
            access_token: String,
        }

        let url = self
            .http
            .build_zed_cloud_url("/internal/users/impersonate")?;
        let request = Request::post(url.as_str())
            .header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {api_token}"))
            .body(
                serde_json::to_string(&ImpersonateUserBody {
                    github_login: login,
                })?
                .into(),
            )?;

        let mut response = http.send(request).await?;
        let mut body = String::new();
        response.body_mut().read_to_string(&mut body).await?;
        anyhow::ensure!(
            response.status().is_success(),
            "admin user request failed {} - {}",
            response.status().as_u16(),
            body,
        );
        let response: ImpersonateUserResponse = serde_json::from_str(&body)?;

        Ok(Credentials {
            user_id: response.user_id,
            access_token: response.access_token,
        })
    }

    pub async fn cached_llm_token(
        &self,
        llm_token: &LlmApiToken,
        organization_id: OrganizationId,
    ) -> Result<String> {
        let system_id = self.telemetry().system_id().map(|x| x.to_string());
        let cloud_client = self.cloud_client();
        match llm_token
            .cached(&cloud_client, system_id, organization_id)
            .await
        {
            Ok(token) => Ok(token),
            Err(ClientApiError::Unauthorized) => {
                self.request_sign_out();
                Err(ClientApiError::Unauthorized).context("Failed to create LLM token")
            }
            Err(err) => Err(anyhow::Error::from(err)),
        }
    }

    /// Sends an authenticated request to the Fanta LLM service, retrying once
    /// with a refreshed token if the server signals that the cached LLM
    /// token is expired or otherwise rejected. Returns the raw response so
    /// callers can inspect headers and stream the body.
    pub async fn authenticated_llm_request(
        &self,
        llm_token: &LlmApiToken,
        organization_id: OrganizationId,
        build_request: impl Fn(&str) -> Result<http_client::Request<http_client::AsyncBody>>,
    ) -> Result<http_client::Response<http_client::AsyncBody>> {
        let http_client = self.http_client();
        let token = self
            .cached_llm_token(llm_token, organization_id.clone())
            .await?;
        let response = http_client.send(build_request(&token)?).await?;
        if !response.needs_llm_token_refresh()
            && response.status() != http_client::http::StatusCode::UNAUTHORIZED
        {
            return Ok(response);
        }
        log::info!("LLM token rejected; refreshing and retrying request");
        let token = self.refresh_llm_token(llm_token, organization_id).await?;
        http_client.send(build_request(&token)?).await
    }

    pub async fn refresh_llm_token(
        &self,
        llm_token: &LlmApiToken,
        organization_id: OrganizationId,
    ) -> Result<String> {
        let system_id = self.telemetry().system_id().map(|x| x.to_string());
        let cloud_client = self.cloud_client();
        match llm_token
            .refresh(&cloud_client, system_id, organization_id)
            .await
        {
            Ok(token) => Ok(token),
            Err(ClientApiError::Unauthorized) => {
                self.request_sign_out();
                return Err(ClientApiError::Unauthorized).context("Failed to create LLM token");
            }
            Err(err) => return Err(anyhow::Error::from(err)),
        }
    }

    pub async fn clear_and_refresh_llm_token(
        &self,
        llm_token: &LlmApiToken,
        organization_id: OrganizationId,
    ) -> Result<String> {
        let system_id = self.telemetry().system_id().map(|x| x.to_string());
        let cloud_client = self.cloud_client();
        match llm_token
            .clear_and_refresh(&cloud_client, system_id, organization_id)
            .await
        {
            Ok(token) => Ok(token),
            Err(ClientApiError::Unauthorized) => {
                self.request_sign_out();
                return Err(ClientApiError::Unauthorized).context("Failed to create LLM token");
            }
            Err(err) => return Err(anyhow::Error::from(err)),
        }
    }

    pub async fn sign_out(self: &Arc<Self>, cx: &AsyncApp) {
        let had_credentials = {
            let mut state = self.state.write();
            state.stored_credentials = None;
            state.credentials.take().is_some()
        };
        if had_credentials {
            ::telemetry::event!("Fanta Workflow", workflow = "sign_out", phase = "completed");
        }
        self.cloud_client.clear_credentials();
        self.disconnect(cx);

        if had_credentials
            && let Err(error) = self.credentials_provider.delete_credentials(cx).await
        {
            log::error!("failed to delete saved credentials: {error:#}");
            self.notify_account(
                "Could not remove your saved sign-in from the system keychain, so Fanta may sign you in again the next time it opens.",
            );
        }
    }

    /// Requests a sign out to be performed asynchronously.
    pub fn request_sign_out(&self) {
        if let Some(sign_out_tx) = self.sign_out_tx.lock().clone() {
            sign_out_tx.unbounded_send(()).ok();
        }
    }

    pub fn disconnect(self: &Arc<Self>, cx: &AsyncApp) {
        self.peer.teardown();
        self.set_status(Status::SignedOut, cx);
    }

    pub fn reconnect(self: &Arc<Self>, cx: &AsyncApp) {
        self.peer.teardown();
        self.set_status(Status::ConnectionLost, cx);
    }

    fn connection_id(&self) -> Result<ConnectionId> {
        if let Status::Connected { connection_id, .. } = *self.status().borrow() {
            Ok(connection_id)
        } else {
            anyhow::bail!("not connected");
        }
    }

    pub fn send<T: EnvelopedMessage>(&self, message: T) -> Result<()> {
        log::debug!("rpc send. client_id:{}, name:{}", self.id(), T::NAME);
        self.peer.send(self.connection_id()?, message)
    }

    pub fn request<T: RequestMessage>(
        &self,
        request: T,
    ) -> impl Future<Output = Result<T::Response>> + use<T> {
        self.request_envelope(request)
            .map_ok(|envelope| envelope.payload)
    }

    pub fn request_stream<T: RequestMessage>(
        &self,
        request: T,
    ) -> impl Future<Output = Result<impl Stream<Item = Result<T::Response>>>> {
        let client_id = self.id.load(Ordering::SeqCst);
        log::debug!(
            "rpc request start. client_id:{}. name:{}",
            client_id,
            T::NAME
        );
        let response = self
            .connection_id()
            .map(|conn_id| self.peer.request_stream(conn_id, request));
        async move {
            let response = response?.await;
            log::debug!(
                "rpc request finish. client_id:{}. name:{}",
                client_id,
                T::NAME
            );
            response
        }
    }

    pub fn request_envelope<T: RequestMessage>(
        &self,
        request: T,
    ) -> impl Future<Output = Result<TypedEnvelope<T::Response>>> + use<T> {
        let client_id = self.id();
        log::debug!(
            "rpc request start. client_id:{}. name:{}",
            client_id,
            T::NAME
        );
        let response = self
            .connection_id()
            .map(|conn_id| self.peer.request_envelope(conn_id, request));
        async move {
            let response = response?.await;
            log::debug!(
                "rpc request finish. client_id:{}. name:{}",
                client_id,
                T::NAME
            );
            response
        }
    }

    pub fn request_dynamic(
        &self,
        envelope: proto::Envelope,
        request_type: &'static str,
    ) -> impl Future<Output = Result<proto::Envelope>> + use<> {
        let client_id = self.id();
        log::debug!(
            "rpc request start. client_id:{}. name:{}",
            client_id,
            request_type
        );
        let response = self
            .connection_id()
            .map(|conn_id| self.peer.request_dynamic(conn_id, envelope, request_type));
        async move {
            let response = response?.await;
            log::debug!(
                "rpc request finish. client_id:{}. name:{}",
                client_id,
                request_type
            );
            Ok(response?.0)
        }
    }

    fn handle_message(self: &Arc<Client>, message: Box<dyn AnyTypedEnvelope>, cx: &AsyncApp) {
        let sender_id = message.sender_id();
        let request_id = message.message_id();
        let type_name = message.payload_type_name();
        let original_sender_id = message.original_sender_id();

        if let Some(future) = ProtoMessageHandlerSet::handle_message(
            &self.handler_set,
            message,
            self.clone().into(),
            cx.clone(),
        ) {
            let client_id = self.id();
            log::debug!(
                "rpc message received. client_id:{}, sender_id:{:?}, type:{}",
                client_id,
                original_sender_id,
                type_name
            );
            cx.spawn(async move |_| match future.await {
                Ok(()) => {
                    log::debug!("rpc message handled. client_id:{client_id}, sender_id:{original_sender_id:?}, type:{type_name}");
                }
                Err(error) => {
                    log::error!("error handling message. client_id:{client_id}, sender_id:{original_sender_id:?}, type:{type_name}, error:{error:#}");
                }
            })
            .detach();
        } else {
            log::info!("unhandled message {}", type_name);
            self.peer
                .respond_with_unhandled_message(sender_id.into(), request_id, type_name)
                .log_err();
        }
    }

    pub fn add_message_to_client_handler(
        self: &Arc<Client>,
        handler: impl Fn(&MessageToClient, &mut App) + Send + Sync + 'static,
    ) {
        self.message_to_client_handlers
            .lock()
            .push(Box::new(handler));
    }

    fn handle_message_to_client(self: &Arc<Client>, message: MessageToClient, cx: &AsyncApp) {
        cx.update(|cx| {
            for handler in self.message_to_client_handlers.lock().iter() {
                handler(&message, cx);
            }
        });
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }
}

impl ProtoClient for Client {
    fn request(
        &self,
        envelope: proto::Envelope,
        request_type: &'static str,
    ) -> BoxFuture<'static, Result<proto::Envelope>> {
        self.request_dynamic(envelope, request_type).boxed()
    }

    fn request_stream(
        &self,
        envelope: proto::Envelope,
        request_type: &'static str,
    ) -> BoxFuture<'static, Result<BoxStream<'static, Result<proto::Envelope>>>> {
        let client_id = self.id();
        let response = self.connection_id().map(|connection_id| {
            self.peer
                .request_stream_dynamic(connection_id, envelope, request_type)
        });

        async move {
            log::debug!(
                "rpc stream request start. client_id:{}. name:{}",
                client_id,
                request_type
            );
            let response = response?.await;
            log::debug!(
                "rpc stream request opened. client_id:{}. name:{}",
                client_id,
                request_type
            );
            response
        }
        .boxed()
    }

    fn send(&self, envelope: proto::Envelope, message_type: &'static str) -> Result<()> {
        log::debug!("rpc send. client_id:{}, name:{}", self.id(), message_type);
        let connection_id = self.connection_id()?;
        self.peer.send_dynamic(connection_id, envelope)
    }

    fn send_response(&self, envelope: proto::Envelope, message_type: &'static str) -> Result<()> {
        log::debug!(
            "rpc respond. client_id:{}, name:{}",
            self.id(),
            message_type
        );
        let connection_id = self.connection_id()?;
        self.peer.send_dynamic(connection_id, envelope)
    }

    fn message_handler_set(&self) -> &Mutex<ProtoMessageHandlerSet> {
        &self.handler_set
    }

    fn is_via_collab(&self) -> bool {
        true
    }

    fn has_wsl_interop(&self) -> bool {
        false
    }
}

/// prefix for the fanta:// url scheme
pub const FANTA_URL_SCHEME: &str = "fanta";

/// A parsed Fanta link that can be handled internally by the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FantaLink {
    /// Join a channel: `fantaisa.net/channel/channel-name-123` or `fanta://channel/channel-name-123`
    Channel { channel_id: u64 },
    /// Open channel notes: `fantaisa.net/channel/channel-name-123/notes` or with heading `notes#heading`
    ChannelNotes {
        channel_id: u64,
        heading: Option<String>,
    },
}

/// Parses the given link into a Fanta link.
///
/// Returns a [`Some`] containing the parsed link if the link is a recognized Fanta link
/// that should be handled internally by the application.
/// Returns [`None`] for links that should be opened in the browser.
pub fn parse_fanta_link(link: &str, cx: &App) -> Option<FantaLink> {
    let server_url = &ClientSettings::get_global(cx).server_url;
    let path = link
        .strip_prefix(server_url)
        .and_then(|result| result.strip_prefix('/'))
        .or_else(|| {
            link.strip_prefix(FANTA_URL_SCHEME)
                .and_then(|result| result.strip_prefix("://"))
        })?;

    let mut parts = path.split('/');

    if parts.next() != Some("channel") {
        return None;
    }

    let slug = parts.next()?;
    let id_str = slug.split('-').next_back()?;
    let channel_id = id_str.parse::<u64>().ok()?;

    let Some(next) = parts.next() else {
        return Some(FantaLink::Channel { channel_id });
    };

    if let Some(heading) = next.strip_prefix("notes#") {
        return Some(FantaLink::ChannelNotes {
            channel_id,
            heading: Some(heading.to_string()),
        });
    }

    if next == "notes" {
        return Some(FantaLink::ChannelNotes {
            channel_id,
            heading: None,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::{FakeServer, parse_authorization_header};

    use clock::FakeSystemClock;
    use gpui::{AppContext as _, BackgroundExecutor, TestAppContext};
    use http_client::FakeHttpClient;
    use parking_lot::Mutex;
    use proto::TypedEnvelope;
    use settings::SettingsStore;
    use std::future;

    #[test]
    fn sign_in_phase_separates_completed_canceled_and_failed_attempts() {
        assert_eq!(sign_in_phase(&Ok(())), "completed");
        assert_eq!(sign_in_phase(&Err(SignInCanceled.into())), "canceled");
        assert_eq!(sign_in_phase(&Err(SignInEndedElsewhere.into())), "canceled");
        assert_eq!(sign_in_phase(&Err(anyhow!("network error"))), "failed");
    }

    #[derive(Default)]
    struct CountingCredentialsProvider {
        credentials: Mutex<Option<(String, Vec<u8>)>>,
        client_for_read: Mutex<Option<std::sync::Weak<Client>>>,
        reads: Mutex<usize>,
        writes: Mutex<usize>,
        deletes: Mutex<usize>,
        fail_writes: Mutex<bool>,
        fail_deletes: Mutex<bool>,
    }

    impl CredentialsProvider for CountingCredentialsProvider {
        fn read_credentials<'a>(
            &'a self,
            _url: &'a str,
            _cx: &'a AsyncApp,
        ) -> Pin<Box<dyn Future<Output = Result<Option<(String, Vec<u8>)>>> + 'a>> {
            async move {
                if let Some(client) = self
                    .client_for_read
                    .lock()
                    .as_ref()
                    .and_then(|client| client.upgrade())
                {
                    assert!(
                        client.state.try_read().is_some(),
                        "client state must be unlocked during credential reads"
                    );
                }
                *self.reads.lock() += 1;
                Ok(self.credentials.lock().clone())
            }
            .boxed_local()
        }

        fn write_credentials<'a>(
            &'a self,
            _url: &'a str,
            username: &'a str,
            password: &'a [u8],
            _cx: &'a AsyncApp,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
            async move {
                *self.writes.lock() += 1;
                anyhow::ensure!(!*self.fail_writes.lock(), "keychain is locked");
                *self.credentials.lock() = Some((username.to_string(), password.to_vec()));
                Ok(())
            }
            .boxed_local()
        }

        fn delete_credentials<'a>(
            &'a self,
            _url: &'a str,
            _cx: &'a AsyncApp,
        ) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>> {
            async move {
                *self.deletes.lock() += 1;
                anyhow::ensure!(!*self.fail_deletes.lock(), "keychain is locked");
                *self.credentials.lock() = None;
                Ok(())
            }
            .boxed_local()
        }
    }

    #[gpui::test]
    async fn test_sign_in_without_preloaded_credentials_releases_client_state_before_keychain_read(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);
        let provider = Arc::new(CountingCredentialsProvider::default());
        let http_client = FakeHttpClient::create(|_request| async move {
            Ok(http_client::Response::builder()
                .status(200)
                .body("".into())
                .unwrap())
        });
        let client = cx.update(|cx| {
            cx.set_global(fanta_credentials_provider::FantaCredentialsProvider(
                provider.clone(),
            ));
            Client::new(Arc::new(FakeSystemClock::new()), http_client, cx)
        });
        *provider.client_for_read.lock() = Some(Arc::downgrade(&client));
        client.override_authenticate(|cx| {
            cx.background_spawn(async {
                Ok(Credentials {
                    user_id: 2,
                    access_token: "new-token".into(),
                })
            })
        });

        let credentials = client.sign_in(true, &cx.to_async()).await.unwrap();
        assert_eq!(credentials.user_id, 2);
        assert_eq!(*provider.reads.lock(), 1);
    }

    #[gpui::test]
    async fn test_sign_out_clears_saved_credentials_without_reading_them_again(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);
        let provider = Arc::new(CountingCredentialsProvider::default());
        *provider.credentials.lock() = Some(("1".into(), b"old-token".to_vec()));
        let http_client = FakeHttpClient::create(|_request| async move {
            Ok(http_client::Response::builder()
                .status(200)
                .body("".into())
                .unwrap())
        });
        let client = cx.update(|cx| {
            cx.set_global(fanta_credentials_provider::FantaCredentialsProvider(
                provider.clone(),
            ));
            Client::new(Arc::new(FakeSystemClock::new()), http_client, cx)
        });
        #[cfg(feature = "mac_app_store")]
        assert!(
            client
                .credentials_provider
                .credentials_url(&cx.to_async())
                .unwrap()
                .ends_with("/mac-app-store")
        );
        client.override_authenticate(|cx| {
            cx.background_spawn(async {
                Ok(Credentials {
                    user_id: 2,
                    access_token: "new-token".into(),
                })
            })
        });

        assert!(client.has_credentials(&cx.to_async()).await);
        assert_eq!(*provider.reads.lock(), 1);

        client.sign_in(true, &cx.to_async()).await.unwrap();
        assert_eq!(*provider.reads.lock(), 1);

        client.sign_out(&cx.to_async()).await;
        assert_eq!(*provider.reads.lock(), 1);
        assert_eq!(*provider.deletes.lock(), 1);
        assert!(provider.credentials.lock().is_none());

        let credentials = client.sign_in(false, &cx.to_async()).await.unwrap();
        assert_eq!(credentials.user_id, 2);
        assert_eq!(*provider.reads.lock(), 1);
        assert_eq!(*provider.writes.lock(), 1);
    }

    #[gpui::test]
    async fn test_sign_out_reports_a_saved_sign_in_it_could_not_remove(cx: &mut TestAppContext) {
        init_test(cx);
        let provider = Arc::new(CountingCredentialsProvider::default());
        *provider.fail_deletes.lock() = true;
        let client = cx.update(|cx| {
            cx.set_global(fanta_credentials_provider::FantaCredentialsProvider(
                provider.clone(),
            ));
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        client.override_authenticate(|cx| {
            cx.background_spawn(async {
                Ok(Credentials {
                    user_id: 2,
                    access_token: "new-token".into(),
                })
            })
        });
        client
            .sign_in(false, &cx.to_async())
            .await
            .expect("sign-in should succeed");

        client.sign_out(&cx.to_async()).await;

        assert_eq!(*client.status().borrow(), Status::SignedOut);
        assert_eq!(*provider.deletes.lock(), 1);
        assert_eq!(
            client.account_notices().borrow().as_deref(),
            Some(
                "Could not remove your saved sign-in from the system keychain, so Fanta may sign you in again the next time it opens."
            )
        );
    }

    #[gpui::test]
    async fn test_sign_in_reports_credentials_it_could_not_save(cx: &mut TestAppContext) {
        init_test(cx);
        let provider = Arc::new(CountingCredentialsProvider::default());
        *provider.fail_writes.lock() = true;
        let client = cx.update(|cx| {
            cx.set_global(fanta_credentials_provider::FantaCredentialsProvider(
                provider.clone(),
            ));
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        client.override_authenticate(|cx| {
            cx.background_spawn(async {
                Ok(Credentials {
                    user_id: 2,
                    access_token: "new-token".into(),
                })
            })
        });

        client
            .sign_in(false, &cx.to_async())
            .await
            .expect("an unsaved sign-in should still sign in");

        assert_eq!(*client.status().borrow(), Status::Authenticated);
        assert_eq!(*provider.writes.lock(), 1);
        assert_eq!(
            client.account_notices().borrow().as_deref(),
            Some(
                "Could not save your sign-in to the system keychain, so you will need to sign in again the next time Fanta opens."
            )
        );
    }

    #[gpui::test]
    async fn test_reported_sign_in_shows_failures_and_can_be_canceled(cx: &mut TestAppContext) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        client.override_authenticate(|cx| {
            cx.background_spawn(async { Err(anyhow!("Could not open the sign-in page.")) })
        });
        cx.update(|cx| client.sign_in_and_report("test", false, cx));
        cx.run_until_parked();
        assert_eq!(
            client.account_notices().borrow().as_deref(),
            Some("Could not sign in: Could not open the sign-in page.")
        );

        client.set_status(Status::SignedOut, &cx.to_async());
        *client.state.write().account_notice.0.borrow_mut() = None;
        client.override_authenticate(|cx| cx.background_spawn(future::pending()));
        cx.update(|cx| client.sign_in_and_report("test", false, cx));
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::Authenticating);

        client.cancel_sign_in(&cx.to_async());
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::SignedOut);
        assert_eq!(client.account_notices().borrow().as_deref(), None);
    }

    #[gpui::test]
    async fn test_second_sign_in_waits_for_the_pending_browser_sign_in(cx: &mut TestAppContext) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        let (finish_tx, finish_rx) = oneshot::channel::<()>();
        let finish_rx = Arc::new(Mutex::new(Some(finish_rx)));
        let attempts = Arc::new(Mutex::new(0));
        client.override_authenticate({
            let attempts = attempts.clone();
            move |cx| {
                *attempts.lock() += 1;
                let finish_rx = finish_rx.lock().take();
                cx.background_spawn(async move {
                    finish_rx.context("a second browser sign-in was started")?.await?;
                    Ok(Credentials {
                        user_id: 2,
                        access_token: "token".into(),
                    })
                })
            }
        });

        let first = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.sign_in_with_optional_connect(false, &cx).await }
        });
        cx.run_until_parked();
        let second = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.sign_in_with_optional_connect(false, &cx).await }
        });
        cx.run_until_parked();
        finish_tx.send(()).ok();
        cx.run_until_parked();

        first.await.expect("the first sign-in should complete");
        second.await.expect("the second sign-in should share the first");
        assert_eq!(*attempts.lock(), 1);
        assert_eq!(*client.status().borrow(), Status::Authenticated);
    }

    #[gpui::test]
    async fn test_dropped_browser_sign_in_does_not_strand_the_next_one(cx: &mut TestAppContext) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        let attempts = Arc::new(Mutex::new(0));
        client.override_authenticate({
            let attempts = attempts.clone();
            move |cx| {
                *attempts.lock() += 1;
                let first_attempt = *attempts.lock() == 1;
                cx.background_spawn(async move {
                    if first_attempt {
                        future::pending::<()>().await;
                    }
                    Ok(Credentials {
                        user_id: 2,
                        access_token: "token".into(),
                    })
                })
            }
        });

        let first = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.sign_in_with_optional_connect(false, &cx).await }
        });
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::Authenticating);
        drop(first);
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::SignedOut);

        let second = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.sign_in_with_optional_connect(false, &cx).await }
        });
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::Authenticated);
        second.await.expect("the next sign-in should run its own attempt");
        assert_eq!(*attempts.lock(), 2);
    }

    #[gpui::test]
    async fn test_cancel_is_refused_while_the_saved_sign_in_is_checked(cx: &mut TestAppContext) {
        init_test(cx);
        let provider = Arc::new(CountingCredentialsProvider::default());
        *provider.credentials.lock() = Some(("1".into(), b"saved-token".to_vec()));
        let (release_tx, release_rx) = oneshot::channel::<()>();
        let release_rx = Arc::new(Mutex::new(Some(release_rx)));
        let http_client = FakeHttpClient::create(move |_request| {
            let release_rx = release_rx.lock().take();
            async move {
                if let Some(release_rx) = release_rx {
                    release_rx.await.ok();
                }
                Ok(http_client::Response::builder()
                    .status(200)
                    .body("{}".into())?)
            }
        });
        let client = cx.update(|cx| {
            cx.set_global(fanta_credentials_provider::FantaCredentialsProvider(
                provider.clone(),
            ));
            Client::new(Arc::new(FakeSystemClock::new()), http_client, cx)
        });

        let sign_in = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.sign_in(true, &cx).await }
        });
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::Authenticating);
        assert!(!client.is_waiting_for_browser());

        client.cancel_sign_in(&cx.to_async());
        assert_eq!(*client.status().borrow(), Status::Authenticating);

        release_tx.send(()).ok();
        sign_in.await.expect("the saved sign-in should be accepted");
        assert_eq!(*client.status().borrow(), Status::Authenticated);
    }

    #[gpui::test]
    async fn test_a_waiting_sign_in_adds_no_notice_of_its_own(cx: &mut TestAppContext) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        client.override_authenticate(|cx| cx.background_spawn(future::pending()));
        cx.update(|cx| {
            client.sign_in_and_report("test", false, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| client.sign_in_and_report("test", false, cx));
        cx.run_until_parked();
        client.cancel_sign_in(&cx.to_async());
        cx.run_until_parked();
        assert_eq!(*client.status().borrow(), Status::SignedOut);
        assert_eq!(client.account_notices().borrow().as_deref(), None);

        let (fail_tx, fail_rx) = oneshot::channel::<()>();
        let fail_rx = Arc::new(Mutex::new(Some(fail_rx)));
        client.override_authenticate(move |cx| {
            let fail_rx = fail_rx.lock().take();
            cx.background_spawn(async move {
                if let Some(fail_rx) = fail_rx {
                    fail_rx.await.ok();
                }
                Err(anyhow!("Could not open the sign-in page."))
            })
        });
        cx.update(|cx| client.sign_in_and_report("test", false, cx));
        cx.run_until_parked();
        cx.update(|cx| client.sign_in_and_report("test", false, cx));
        cx.run_until_parked();
        fail_tx.send(()).ok();
        cx.run_until_parked();
        assert_eq!(
            client.account_notices().borrow().as_deref(),
            Some("Could not sign in: Could not open the sign-in page.")
        );
    }

    #[gpui::test]
    async fn test_sign_in_action_reports_failures(cx: &mut TestAppContext) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_200_response(),
                cx,
            )
        });
        client.override_authenticate(|cx| {
            cx.background_spawn(async {
                Err(anyhow!(
                    "Sign-in timed out after 10 minutes. Please try signing in again."
                ))
            })
        });
        cx.update(|cx| {
            init(&client, cx);
            cx.dispatch_action(&SignIn);
        });
        cx.run_until_parked();

        assert_eq!(
            client.account_notices().borrow().as_deref(),
            Some(
                "Could not sign in: Sign-in timed out after 10 minutes. Please try signing in again."
            )
        );
    }

    #[test]
    fn test_browser_sign_in_callback_ignores_invalid_requests() -> Result<()> {
        let (public_key, private_key) = rpc::auth::keypair()?;
        for path in [
            "/favicon.ico",
            "/",
            "/?user_id=42",
            "/?user_id=invalid&access_token=invalid",
            "/?user_id=42&access_token=invalid",
            "http://localhost/?user_id=42&access_token=invalid",
        ] {
            assert!(Client::parse_browser_sign_in_callback(path, &private_key).is_none());
        }

        for format in [
            rpc::auth::EncryptionFormat::V0,
            rpc::auth::EncryptionFormat::V1,
        ] {
            let encrypted = public_key.encrypt_string("test-access-token", format)?;
            let query = serde_urlencoded::to_string([
                ("user_id", "42"),
                ("access_token", encrypted.as_str()),
            ])?;
            let credentials =
                Client::parse_browser_sign_in_callback(&format!("/?{query}"), &private_key)
                    .context("valid callback was rejected after invalid requests")?;
            assert_eq!(credentials.user_id, 42);
            assert_eq!(credentials.access_token, "test-access-token");
        }
        Ok(())
    }

    #[gpui::test]
    async fn test_browser_sign_in_timeout_and_cancellation(
        cx: &mut TestAppContext,
        executor: BackgroundExecutor,
    ) {
        init_test(cx);
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let mut authentication = client.authenticate_with_browser(&cx.to_async());
        while cx.opened_url().is_none() {
            assert!(
                executor.tick(),
                "browser sign-in did not open its URL: {:?}",
                (&mut authentication).now_or_never().and_then(Result::err)
            );
        }
        while executor.tick() {}

        executor.advance_clock(Duration::from_secs(101));
        while executor.tick() {}
        assert!((&mut authentication).now_or_never().is_none());

        executor.advance_clock(Duration::from_secs(499));
        while executor.tick() {}
        assert_eq!(
            authentication
                .await
                .err()
                .map(|error| error.to_string())
                .as_deref(),
            Some("Sign-in timed out after 10 minutes. Please try signing in again.")
        );
        assert!(matches!(
            *client.status().borrow(),
            Status::AuthenticationError
        ));

        client.set_status(Status::SignedOut, &cx.to_async());
        let previous_url = cx.opened_url();
        let authentication = client.authenticate_with_browser(&cx.to_async());
        while cx.opened_url() == previous_url {
            assert!(executor.tick(), "retry did not open a new sign-in URL");
        }
        drop(authentication);
        while executor.tick() {}
        executor.advance_clock(Duration::from_secs(601));
        while executor.tick() {}
        assert!(matches!(*client.status().borrow(), Status::SignedOut));
    }

    #[test]
    fn test_proxy_settings_trims_and_ignores_empty_proxy() {
        let mut content = SettingsContent::default();
        content.proxy = Some("   ".to_owned());
        assert_eq!(ProxySettings::from_settings(&content).proxy, None);

        content.proxy = Some("http://127.0.0.1:10809".to_owned());
        assert_eq!(
            ProxySettings::from_settings(&content).proxy.as_deref(),
            Some("http://127.0.0.1:10809")
        );
    }

    #[gpui::test(iterations = 10)]
    async fn test_reconnection(cx: &mut TestAppContext) {
        init_test(cx);
        let user_id = 5;
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let server = FakeServer::for_client(user_id, &client, cx).await;
        let mut status = client.status();
        assert!(matches!(
            status.next().await,
            Some(Status::Connected { .. })
        ));
        assert_eq!(server.auth_count(), 1);

        server.forbid_connections();
        server.disconnect();
        while !matches!(status.next().await, Some(Status::ReconnectionError { .. })) {}

        server.allow_connections();
        cx.executor().advance_clock(Duration::from_secs(10));
        while !matches!(status.next().await, Some(Status::Connected { .. })) {}
        assert_eq!(server.auth_count(), 1); // Client reused the cached credentials when reconnecting

        server.forbid_connections();
        server.disconnect();
        while !matches!(status.next().await, Some(Status::ReconnectionError { .. })) {}

        // Clear cached credentials after authentication fails
        server.roll_access_token();
        server.allow_connections();
        cx.executor().run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(10));
        while !matches!(status.next().await, Some(Status::Connected { .. })) {}
        assert_eq!(server.auth_count(), 2); // Client re-authenticated due to an invalid token
    }

    #[gpui::test(iterations = 10)]
    async fn test_auth_failure_during_reconnection(cx: &mut TestAppContext) {
        init_test(cx);
        let http_client = FakeHttpClient::with_200_response();
        let client =
            cx.update(|cx| Client::new(Arc::new(FakeSystemClock::new()), http_client.clone(), cx));
        let server = FakeServer::for_client(42, &client, cx).await;
        let mut status = client.status();
        assert!(matches!(
            status.next().await,
            Some(Status::Connected { .. })
        ));
        assert_eq!(server.auth_count(), 1);

        // Simulate an auth failure during reconnection.
        http_client
            .as_fake()
            .replace_handler(|_, _request| async move {
                Ok(http_client::Response::builder()
                    .status(503)
                    .body("".into())
                    .unwrap())
            });
        server.disconnect();
        while !matches!(status.next().await, Some(Status::ReconnectionError { .. })) {}

        // Restore the ability to authenticate.
        http_client
            .as_fake()
            .replace_handler(|_, _request| async move {
                Ok(http_client::Response::builder()
                    .status(200)
                    .body("".into())
                    .unwrap())
            });
        cx.executor().advance_clock(Duration::from_secs(10));
        while !matches!(status.next().await, Some(Status::Connected { .. })) {}
        assert_eq!(server.auth_count(), 1); // Client reused the cached credentials when reconnecting
    }

    #[gpui::test(iterations = 10)]
    async fn test_connection_timeout(executor: BackgroundExecutor, cx: &mut TestAppContext) {
        init_test(cx);
        let user_id = 5;
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let mut status = client.status();

        // Time out when client tries to connect.
        client.override_authenticate(move |cx| {
            cx.background_spawn(async move {
                Ok(Credentials {
                    user_id,
                    access_token: "token".into(),
                })
            })
        });
        client.override_establish_connection(|_, cx| {
            cx.background_spawn(async move {
                future::pending::<()>().await;
                unreachable!()
            })
        });
        let auth_and_connect = cx.spawn({
            let client = client.clone();
            |cx| async move { client.connect(false, &cx).await }
        });
        executor.run_until_parked();
        assert!(matches!(status.next().await, Some(Status::Connecting)));

        executor.advance_clock(CONNECTION_TIMEOUT);
        assert!(matches!(status.next().await, Some(Status::ConnectionError)));
        auth_and_connect.await.into_response().unwrap_err();

        // Allow the connection to be established.
        let server = FakeServer::for_client(user_id, &client, cx).await;
        assert!(matches!(
            status.next().await,
            Some(Status::Connected { .. })
        ));

        // Disconnect client.
        server.forbid_connections();
        server.disconnect();
        while !matches!(status.next().await, Some(Status::ReconnectionError { .. })) {}

        // Time out when re-establishing the connection.
        server.allow_connections();
        client.override_establish_connection(|_, cx| {
            cx.background_spawn(async move {
                future::pending::<()>().await;
                unreachable!()
            })
        });
        executor.advance_clock(2 * INITIAL_RECONNECTION_DELAY);
        assert!(matches!(status.next().await, Some(Status::Reconnecting)));

        executor.advance_clock(CONNECTION_TIMEOUT);
        assert!(matches!(
            status.next().await,
            Some(Status::ReconnectionError { .. })
        ));
    }

    #[gpui::test(iterations = 10)]
    async fn test_reauthenticate_only_if_unauthorized(cx: &mut TestAppContext) {
        init_test(cx);
        let auth_count = Arc::new(Mutex::new(0));
        let http_client = FakeHttpClient::create(|_request| async move {
            Ok(http_client::Response::builder()
                .status(200)
                .body("".into())
                .unwrap())
        });
        let client =
            cx.update(|cx| Client::new(Arc::new(FakeSystemClock::new()), http_client.clone(), cx));
        client.override_authenticate({
            let auth_count = auth_count.clone();
            move |cx| {
                let auth_count = auth_count.clone();
                cx.background_spawn(async move {
                    *auth_count.lock() += 1;
                    Ok(Credentials {
                        user_id: 1,
                        access_token: auth_count.lock().to_string(),
                    })
                })
            }
        });

        let credentials = client.sign_in(false, &cx.to_async()).await.unwrap();
        assert_eq!(*auth_count.lock(), 1);
        assert_eq!(credentials.access_token, "1");

        // If credentials are still valid, signing in doesn't trigger authentication.
        let credentials = client.sign_in(false, &cx.to_async()).await.unwrap();
        assert_eq!(*auth_count.lock(), 1);
        assert_eq!(credentials.access_token, "1");

        // If the server is unavailable, signing in doesn't trigger authentication.
        http_client
            .as_fake()
            .replace_handler(|_, _request| async move {
                Ok(http_client::Response::builder()
                    .status(503)
                    .body("".into())
                    .unwrap())
            });
        client.sign_in(false, &cx.to_async()).await.unwrap_err();
        assert_eq!(*auth_count.lock(), 1);

        // If credentials became invalid, signing in triggers authentication.
        http_client
            .as_fake()
            .replace_handler(|_, request| async move {
                let credentials = parse_authorization_header(&request).unwrap();
                if credentials.access_token == "2" {
                    Ok(http_client::Response::builder()
                        .status(200)
                        .body("".into())
                        .unwrap())
                } else {
                    Ok(http_client::Response::builder()
                        .status(401)
                        .body("".into())
                        .unwrap())
                }
            });
        let credentials = client.sign_in(false, &cx.to_async()).await.unwrap();
        assert_eq!(*auth_count.lock(), 2);
        assert_eq!(credentials.access_token, "2");
    }

    #[gpui::test]
    async fn test_sign_in_reports_connection_failure(cx: &mut TestAppContext) {
        init_test(cx);
        let http_client = FakeHttpClient::create(|_request| async move {
            Ok(http_client::Response::builder()
                .status(200)
                .body("".into())
                .unwrap())
        });
        let client =
            cx.update(|cx| Client::new(Arc::new(FakeSystemClock::new()), http_client.clone(), cx));
        client.override_authenticate(move |cx| {
            cx.background_spawn(async move {
                Ok(Credentials {
                    user_id: 1,
                    access_token: "token".into(),
                })
            })
        });

        // Sign in once so that the credentials are cached on the client.
        client.sign_in(false, &cx.to_async()).await.unwrap();

        // Simulate a transport-level failure (DNS/TCP/TLS/timeout) where the
        // request never receives a response while validating cached credentials.
        http_client
            .as_fake()
            .replace_handler(|_, _request| async move {
                Err(anyhow!("connection reset by peer").context("boom"))
            });

        let error = client.sign_in(false, &cx.to_async()).await.unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            "failed to validate credentials: boom: connection reset by peer"
        );
    }

    #[gpui::test(iterations = 10)]
    async fn test_authenticating_more_than_once(
        cx: &mut TestAppContext,
        executor: BackgroundExecutor,
    ) {
        init_test(cx);
        let auth_count = Arc::new(Mutex::new(0));
        let dropped_auth_count = Arc::new(Mutex::new(0));
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        client.override_authenticate({
            let auth_count = auth_count.clone();
            let dropped_auth_count = dropped_auth_count.clone();
            move |cx| {
                let auth_count = auth_count.clone();
                let dropped_auth_count = dropped_auth_count.clone();
                cx.background_spawn(async move {
                    *auth_count.lock() += 1;
                    let _drop = util::defer(move || *dropped_auth_count.lock() += 1);
                    future::pending::<()>().await;
                    unreachable!()
                })
            }
        });

        let _authenticate = cx.spawn({
            let client = client.clone();
            move |cx| async move { client.connect(false, &cx).await }
        });
        executor.run_until_parked();
        assert_eq!(*auth_count.lock(), 1);
        assert_eq!(*dropped_auth_count.lock(), 0);

        let _authenticate = cx.spawn(|cx| async move { client.connect(false, &cx).await });
        executor.run_until_parked();
        assert_eq!(*auth_count.lock(), 2);
        assert_eq!(*dropped_auth_count.lock(), 1);
    }

    #[gpui::test]
    async fn test_subscribing_to_entity(cx: &mut TestAppContext) {
        init_test(cx);
        let user_id = 5;
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let server = FakeServer::for_client(user_id, &client, cx).await;

        let (done_tx1, done_rx1) = async_channel::unbounded();
        let (done_tx2, done_rx2) = async_channel::unbounded();
        AnyProtoClient::from(client.clone()).add_entity_message_handler(
            move |entity: Entity<TestEntity>, _: TypedEnvelope<proto::JoinProject>, cx| {
                match entity.read_with(&cx, |entity, _| entity.id) {
                    1 => done_tx1.try_send(()).unwrap(),
                    2 => done_tx2.try_send(()).unwrap(),
                    _ => unreachable!(),
                }
                async { Ok(()) }
            },
        );
        let entity1 = cx.new(|_| TestEntity {
            id: 1,
            subscription: None,
        });
        let entity2 = cx.new(|_| TestEntity {
            id: 2,
            subscription: None,
        });
        let entity3 = cx.new(|_| TestEntity {
            id: 3,
            subscription: None,
        });

        let _subscription1 = client
            .subscribe_to_entity(1)
            .unwrap()
            .set_entity(&entity1, &cx.to_async());
        let _subscription2 = client
            .subscribe_to_entity(2)
            .unwrap()
            .set_entity(&entity2, &cx.to_async());
        // Ensure dropping a subscription for the same entity type still allows receiving of
        // messages for other entity IDs of the same type.
        let subscription3 = client
            .subscribe_to_entity(3)
            .unwrap()
            .set_entity(&entity3, &cx.to_async());
        drop(subscription3);

        server.send(proto::JoinProject {
            project_id: 1,
            committer_name: None,
            committer_email: None,
            features: Vec::new(),
        });
        server.send(proto::JoinProject {
            project_id: 2,
            committer_name: None,
            committer_email: None,
            features: Vec::new(),
        });
        done_rx1.recv().await.unwrap();
        done_rx2.recv().await.unwrap();
    }

    #[gpui::test]
    async fn test_subscribing_after_dropping_subscription(cx: &mut TestAppContext) {
        init_test(cx);
        let user_id = 5;
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let server = FakeServer::for_client(user_id, &client, cx).await;

        let entity = cx.new(|_| TestEntity::default());
        let (done_tx1, _done_rx1) = async_channel::unbounded();
        let (done_tx2, done_rx2) = async_channel::unbounded();
        let subscription1 = client.add_message_handler(
            entity.downgrade(),
            move |_, _: TypedEnvelope<proto::Ping>, _| {
                done_tx1.try_send(()).unwrap();
                async { Ok(()) }
            },
        );
        drop(subscription1);
        let _subscription2 = client.add_message_handler(
            entity.downgrade(),
            move |_, _: TypedEnvelope<proto::Ping>, _| {
                done_tx2.try_send(()).unwrap();
                async { Ok(()) }
            },
        );
        server.send(proto::Ping {});
        done_rx2.recv().await.unwrap();
    }

    #[gpui::test]
    async fn test_dropping_subscription_in_handler(cx: &mut TestAppContext) {
        init_test(cx);
        let user_id = 5;
        let client = cx.update(|cx| {
            Client::new(
                Arc::new(FakeSystemClock::new()),
                FakeHttpClient::with_404_response(),
                cx,
            )
        });
        let server = FakeServer::for_client(user_id, &client, cx).await;

        let entity = cx.new(|_| TestEntity::default());
        let (done_tx, done_rx) = async_channel::unbounded();
        let subscription = client.add_message_handler(
            entity.clone().downgrade(),
            move |entity: Entity<TestEntity>, _: TypedEnvelope<proto::Ping>, mut cx| {
                entity
                    .update(&mut cx, |entity, _| entity.subscription.take())
                    .unwrap();
                done_tx.try_send(()).unwrap();
                async { Ok(()) }
            },
        );
        entity.update(cx, |entity, _| {
            entity.subscription = Some(subscription);
        });
        server.send(proto::Ping {});
        done_rx.recv().await.unwrap();
    }

    #[derive(Default)]
    struct TestEntity {
        id: usize,
        subscription: Option<Subscription>,
    }

    fn init_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings_store = SettingsStore::test(cx);
            cx.set_global(settings_store);
        });
    }
}
