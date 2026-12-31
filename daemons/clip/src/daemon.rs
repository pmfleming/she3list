use std::sync::Arc;

use anyhow::{Context, Result};
use clip_api::{
    API,
    events::{Data, Event},
    replies::{self, Cancelled, ErrorCode, Reply, RequestKind},
};
use serde_json::Value;
use shelllist_daemon_tokio::{EventEmitter, OwnedTaskRegistry, SocketSession};
use zbus::{connection, message::Header, object_server::SignalEmitter};

use crate::{Config, api::ApiService, backend::ClipboardBackend, history::HistoryBackend};

mod owner;
mod socket;
mod subscription;

pub use clip_api::{BUS_NAME, INTERFACE, OBJECT_PATH};

#[derive(Clone)]
enum Caller {
    Dbus(String),
    Socket(SocketSession),
}
impl Caller {
    fn id(&self) -> &str {
        match self {
            Self::Dbus(owner) => owner,
            Self::Socket(session) => session.owner(),
        }
    }
    async fn dispatch(
        self,
        owners: owner::Owners,
        api: Arc<ApiService>,
        method: String,
        params: Value,
    ) -> Value {
        match self {
            Self::Dbus(owner) => owners.dispatch(&api, &method, params, owner).await,
            Self::Socket(session) => {
                if session.is_closed() {
                    return caller_unavailable();
                }
                let response = api
                    .dispatch_owned(&method, params, Some(session.owner().into()))
                    .await;
                // This also covers resources accepted after disconnect cleanup.
                if session.is_closed() {
                    api.release_owner(session.owner()).await;
                }
                response
            }
        }
    }
}

pub struct ClipDaemon {
    boundary: shelllist_daemon_tokio::ServiceBoundary,
    api: Arc<ApiService>,
    owners: owner::Owners,
    history_events: tokio::sync::broadcast::Sender<subscription::HistoryUpdate>,
    subscriptions: Arc<OwnedTaskRegistry>,
    _workers: shelllist_daemon_tokio::TaskGroup,
}

impl ClipDaemon {
    fn new(
        api: Arc<ApiService>,
        history_events: tokio::sync::broadcast::Sender<subscription::HistoryUpdate>,
        owners: owner::Owners,
    ) -> Self {
        let workers = shelllist_daemon_tokio::TaskGroup::default();
        let events = api.operation_events();
        let observed = api.clone();
        workers.spawn("clipboard-operations", async move {
            observed.observe_operations(events).await
        });
        workers.spawn(
            "clipboard-history",
            subscription::observe_history(api.clone(), history_events.clone()),
        );
        Self {
            _workers: workers,
            boundary: shelllist_daemon_tokio::ServiceBoundary::with_limits(
                API,
                4,
                16,
                shelllist_daemon_core::MAX_JSONL_REQUEST_BYTES,
                shelllist_daemon_core::MAX_JSONL_REQUEST_BYTES,
            ),
            api,
            owners,
            history_events,
            subscriptions: Arc::new(OwnedTaskRegistry::default()),
        }
    }

    async fn call_owned(&self, method: &str, params_json: &str, caller: Caller) -> String {
        let admitted = match self.boundary.call(Some(caller.id()), method, params_json) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        let params: Value = match serde_json::from_str(params_json) {
            Ok(value) => value,
            Err(_) => {
                return invalid_params().to_string();
            }
        };
        let owners = self.owners.clone();
        let api = self.api.clone();
        let method = method.to_owned();
        // Keep the shared admission and late-work cleanup alive when a waiter
        // disappears. This unclassified boundary has no policy for run().
        tokio::spawn(async move {
            let response = caller.dispatch(owners, api, method, params).await;
            tokio::task::spawn_blocking(move || admitted.encode(&response)).await
        })
        .await
        .ok()
        .and_then(|result| result.ok())
        .unwrap_or_else(|| outcome_unknown().to_string())
    }

    /// Socket ingress. The JSONL socket has already parsed and size-bounded the
    /// request, and bounds the response line it writes, so values pass straight
    /// through instead of round-tripping JSON text through the D-Bus entry point.
    async fn call_value(&self, method: &str, params: Value, caller: Caller) -> Value {
        let admitted = match self.boundary.raw(Some(caller.id()), method, 0) {
            Ok(admitted) => admitted,
            Err(response) => {
                return serde_json::from_str(&response).unwrap_or_else(|_| outcome_unknown());
            }
        };
        let owners = self.owners.clone();
        let api = self.api.clone();
        let method = method.to_owned();
        // As in call_owned: admission and late-work cleanup outlive a lost waiter.
        tokio::spawn(async move {
            let response = caller.dispatch(owners, api, method, params).await;
            drop(admitted);
            response
        })
        .await
        .unwrap_or_else(|_| outcome_unknown())
    }

    async fn subscribe_owned(
        &self,
        streams: Vec<String>,
        owner: String,
        destination: EventEmitter<'static>,
        stop: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> String {
        let admitted = match self.boundary.subscribe(Some(&owner), &streams) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        admitted.encoded(subscription::start(self, streams, owner, destination, stop).await)
    }

    async fn cancel_owned(&self, request_id: &str, owner: Option<&str>) -> String {
        let _admitted = match self.boundary.cancel(owner, request_id) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        if self.subscriptions.cancel_owned(request_id, owner).await {
            return cancelled(request_id, RequestKind::Subscription);
        }
        if self.api.cancel_operation_owned(request_id, owner).await {
            return cancelled(request_id, RequestKind::Operation);
        }
        replies::error(
            ErrorCode::RequestNotFound,
            "No owned cancellable request; an operation may already be committing",
        )
        .to_string()
    }
}

#[zbus::interface(name = "org.laufan.ClipDaemon2")]
impl ClipDaemon {
    async fn call(
        &self,
        method: &str,
        params_json: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> String {
        let Some(owner) = header.sender() else {
            return caller_unavailable().to_string();
        };
        self.call_owned(method, params_json, Caller::Dbus(owner.to_string()))
            .await
    }
    async fn subscribe(
        &self,
        streams: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> String {
        let Some(owner) = header.sender().map(|sender| sender.to_owned()) else {
            return replies::error(
                ErrorCode::SubscriptionUnavailable,
                "D-Bus caller identity is unavailable",
            )
            .to_string();
        };
        let monitor = self.subscriptions.owner_monitor(emitter.connection());
        let watched = owner.to_string();
        let destination = emitter.set_destination(owner.clone().into()).to_owned();
        self.subscribe_owned(streams, owner.to_string(), destination.into(), async move {
            let _ = monitor.wait(&watched).await;
        })
        .await
    }
    /// Binary D-Bus compatibility; JSON text/file publication uses the same API.
    async fn publish(
        &self,
        mime: &str,
        bytes: Vec<u8>,
        #[zbus(header)] header: Header<'_>,
    ) -> String {
        let admitted =
            match self
                .boundary
                .raw(header.sender().map(|s| s.as_str()), mime, bytes.len())
            {
                Ok(admitted) => admitted,
                Err(response) => return response,
            };
        admitted.encode(
            &self
                .api
                .publish_selection_owned(mime, bytes, header.sender().map(|s| s.as_str()))
                .await,
        )
    }
    async fn cancel(&self, request_id: &str, #[zbus(header)] header: Header<'_>) -> String {
        self.cancel_owned(request_id, header.sender().map(|s| s.as_str()))
            .await
    }
    #[zbus(signal)]
    async fn event(emitter: &SignalEmitter<'_>, stream: &str, event_json: &str)
    -> zbus::Result<()>;
}

fn cancelled(id: &str, kind: RequestKind) -> String {
    let cancelled = id.into();
    replies::success(Reply::Cancelled(Cancelled { cancelled, kind })).to_string()
}

fn caller_unavailable() -> Value {
    replies::error(
        ErrorCode::OwnerUnavailable,
        "Clipboard caller is unavailable",
    )
}

fn invalid_params() -> Value {
    replies::error(ErrorCode::ValidationError, "Invalid params JSON")
}

fn outcome_unknown() -> Value {
    replies::error(
        ErrorCode::OutcomeUnknown,
        "Clipboard outcome is unknown; do not replay",
    )
}

async fn emit_event(
    emitter: &EventEmitter<'_>,
    stream: &str,
    event: &str,
    subscription_id: &str,
    data: Data,
) {
    let value = Event::new(stream, event, subscription_id, data).into_value();
    // Synchronous enqueue is deliberately fail-closed for socket slow readers.
    let result = match emitter {
        EventEmitter::Socket(session) => session.try_emit(stream, value),
        _ => emitter.emit(INTERFACE, stream, value).await,
    };
    if let Err(error) = result {
        tracing::warn!(%stream, %error, "clipboard subscription delivery failed");
    }
}

/// The whole daemon, from opening the history to closing it, on the session bus and the
/// socket. Ends in good order once `stop` is ready, and with an error if the history can
/// no longer be trusted; a restart recovers it. One that is damaged at the start is left as
/// it is, and the daemon runs without.
///
/// `stop` is first looked at when the daemon answers, so it must keep a stop from before.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    let folders = config.clone();
    let opened = tokio::task::spawn_blocking(move || HistoryBackend::open(&folders));
    let backend = match opened.await? {
        Err(damage) if damage.kind == crate::backend::BackendErrorKind::Damaged => {
            return run_without_history(config, damage, stop).await;
        }
        opened => Arc::new(opened?),
    };
    // Opening/validating storage must finish before capture can be admitted.
    let store_backend = backend.clone();
    let store = tokio::task::spawn_blocking(move || store_backend.store()).await??;
    let capture = Arc::new(crate::capture::Controller::new(backend.clone()));
    let recovery = capture.recovery_required();
    let settings =
        crate::settings::SettingsManager::with_store(config.settings, capture.clone(), store);
    let api = Arc::new(ApiService::with_settings(backend.clone(), settings));
    let janitor = tokio::spawn(backend.as_ref().clone().maintain_artifacts());
    // An uncertain capture commit latches capture for this process. Shut down
    // through the normal path and fail, so `Restart=on-failure` brings capture
    // back after startup storage recovery instead of leaving it off until re-login.
    let result = serve(api, config.runtime_dir, stop, async move {
        anyhow::anyhow!(
            "{}; restarting to recover clipboard history",
            recovery.await
        )
    })
    .await;
    janitor.abort();
    let stopped = crate::capture::CaptureControl::shutdown(capture.as_ref())
        .await
        .map_err(anyhow::Error::msg);
    // Backend shutdown fences operations, drains accepted work, checkpoints,
    // and releases the database only after capture has stopped.
    let drained = backend.shutdown().await.map_err(anyhow::Error::from);
    result.and(stopped).and(drained)
}
/// The person decides what becomes of a damaged history. Until then it stays as it is, and
/// nothing is recorded. Whoever asks for the history is told why there is none.
async fn run_without_history(
    config: Config,
    damage: crate::backend::BackendError,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let backend = Arc::new(HistoryBackend::without_history(&config, &damage));
    let reason = backend
        .store()
        .err()
        .map_or_else(String::new, |it| it.to_string());
    tracing::error!(%reason, "clip-daemon starts without a history");
    let settings = crate::settings::SettingsManager::without_history(config.settings, reason);
    let api = Arc::new(ApiService::with_settings(backend.clone(), settings));
    let result = serve(api, config.runtime_dir, stop, std::future::pending()).await;
    result.and(backend.shutdown().await.map_err(Into::into))
}
pub async fn run_with_capture(
    config: Config,
    backend: Arc<dyn ClipboardBackend>,
    capture: Arc<dyn crate::capture::CaptureControl>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let result = serve(
        Arc::new(ApiService::with_capture(
            backend,
            config.settings,
            capture.clone(),
        )),
        config.runtime_dir,
        stop,
        std::future::pending(),
    )
    .await;
    let shutdown = capture.shutdown().await.map_err(anyhow::Error::msg);
    result.and(shutdown)
}
/// Track resource owners, export the interface and claim the bus name.
/// Returns the owner tracker and the subscription registry to shut down.
async fn export(
    connection: &zbus::Connection,
    api: Arc<ApiService>,
    tasks: &shelllist_daemon_tokio::TaskGroup,
) -> Result<(owner::Owners, Arc<OwnedTaskRegistry>)> {
    let owners = owner::Owners::start(connection.clone(), api.clone(), tasks).await?;
    let daemon = ClipDaemon::new(api, tokio::sync::broadcast::channel(32).0, owners.clone());
    let subscriptions = daemon.subscriptions.clone();
    connection
        .object_server()
        .at(OBJECT_PATH, daemon)
        .await
        .context("export clip-daemon interface")?;
    // Preserve D-Bus activation ordering and singleton capture ownership.
    connection
        .request_name(BUS_NAME)
        .await
        .context("claim clip-daemon bus name")?;
    Ok((owners, subscriptions))
}
/// Serves until `stop`, the socket listener ending, or `failure`,
/// which ends the service with that error after the normal teardown.
async fn serve(
    api: Arc<ApiService>,
    runtime_dir: Option<std::path::PathBuf>,
    stop: impl Future<Output = ()>,
    failure: impl std::future::Future<Output = anyhow::Error>,
) -> Result<()> {
    let tasks = shelllist_daemon_tokio::TaskGroup::default();
    let connection = connection::Builder::session()
        .build()
        .await
        .context("start clip-daemon D-Bus service")?;
    let (owners, subscriptions) = export(&connection, api.clone(), &tasks).await?;
    api.initialize().await;
    let (stop_listener, stopped) = tokio::sync::oneshot::channel();
    let socket_connection = connection.clone();
    let mut listener = tokio::spawn(socket::listen(socket_connection, runtime_dir, async {
        let _ = stopped.await;
    }));
    tracing::info!(
        bus_name = BUS_NAME,
        object_path = OBJECT_PATH,
        "clip-daemon started"
    );
    let (result, ended) = tokio::select! {
        () = stop => (Ok(()), false),
        error = failure => {
            tracing::error!(%error, "clip-daemon is stopping after a capture storage failure");
            (Err(error), false)
        }
        result = &mut listener => (result.context("join clipboard socket listener").and_then(|r|r), true),
    };
    // Invalidate capture before waiting for client/resource teardown. This
    // barrier also settles clipboard submissions already accepted by capture.
    let capture_result = api.stop_capture().await.map_err(anyhow::Error::msg);
    let _ = stop_listener.send(());
    let socket_result = if ended {
        Ok(())
    } else {
        listener
            .await
            .context("join clipboard socket shutdown")
            .and_then(|r| r)
    };
    owners.shutdown(&api).await;
    let closed = connection
        .close()
        .await
        .context("close clip-daemon D-Bus service");
    subscriptions.shutdown().await;
    tasks.shutdown().await;
    result.and(capture_result).and(socket_result).and(closed)
}
