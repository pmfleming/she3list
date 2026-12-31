use std::sync::Arc;

use anyhow::{Context, Result};
use serde_json::Value;
use shelllist_daemon_core::persistence::PersistenceData;
use shelllist_daemon_tokio::{EventEmitter, OwnedTaskRegistry, directed_emitter};
use tokio::sync::{broadcast, watch};
use zbus::{connection, message::Header, object_server::SignalEmitter};

use app_api::{
    API, BUS_NAME, INTERFACE, OBJECT_PATH,
    events::{Event, SubscribedData},
    methods::Method,
    replies::{self, Cancelled, ErrorCode, Reply, RequestKind, Subscribed, Subscription},
    stream,
};

use crate::{
    Config,
    api::{ApiService, unsupported_method},
    service::{ApplicationService, StateRevision},
};

mod socket;

pub struct AppDaemon {
    boundary: shelllist_daemon_tokio::ServiceBoundary,
    api: Arc<ApiService>,
    applications: Arc<ApplicationService>,
    subscriptions: Arc<OwnedTaskRegistry>,
}

impl AppDaemon {
    async fn call_owned(&self, method: &str, params_json: &str, owner: Option<String>) -> String {
        let Some(declared) = Method::parse(method) else {
            return unsupported_method(method).to_string();
        };
        let admitted = match self.boundary.call_policy(
            owner.as_deref(),
            method,
            params_json,
            declared.policy(),
        ) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        let params: Value = match serde_json::from_str(params_json) {
            Ok(value) => value,
            Err(error) => {
                return replies::error(
                    ErrorCode::ValidationError,
                    format!("invalid params JSON: {error}"),
                )
                .to_string();
            }
        };
        let api = self.api.clone();
        let method = declared.name();
        admitted
            .run(async move { api.dispatch_owned(method, params, owner).await })
            .await
    }

    async fn subscribe_owned(
        &self,
        streams: Vec<String>,
        owner: Option<String>,
        destination: EventEmitter<'static>,
        stop: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> String {
        let _admitted = match self.boundary.subscribe(owner.as_deref(), &streams) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        let _permit = match self.applications.request_permit().await {
            Ok(permit) => permit,
            Err(error) => {
                return replies::error(ErrorCode::DaemonUnavailable, error.to_string()).to_string();
            }
        };
        let selected = match selected_streams(&streams) {
            Ok(selected) => selected,
            Err(stream) => {
                return replies::error(
                    ErrorCode::UnsupportedStream,
                    format!("Unsupported app-api stream: {stream}"),
                )
                .to_string();
            }
        };
        let id = self.subscriptions.next_id("subscription");
        let changes = self.applications.subscribe_state();
        let operations = self.applications.subscribe_operations();
        let applications = Arc::clone(&self.applications);
        let events = forward_events(
            applications,
            changes,
            operations,
            destination,
            id.clone(),
            selected,
            owner.clone(),
        );
        if let Err(error) = self
            .subscriptions
            .spawn_until(id.clone(), owner, stop, events)
        {
            return replies::error(ErrorCode::SubscriptionUnavailable, error.to_string())
                .to_string();
        }
        replies::success(Reply::Subscribed(Subscribed {
            subscription: Subscription { id },
        }))
        .to_string()
    }

    async fn cancel_owned(&self, request_id: &str, owner: Option<&str>) -> String {
        let _admitted = match self.boundary.cancel(owner, request_id) {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        if self.subscriptions.cancel_owned(request_id, owner).await {
            return replies::success(Reply::Cancelled(Cancelled {
                cancelled: request_id.into(),
                kind: RequestKind::Subscription,
            }))
            .to_string();
        }
        if self
            .applications
            .cancel_operation_owned(request_id, owner)
            .await
            .is_some()
        {
            return replies::success(Reply::Cancelled(Cancelled {
                cancelled: request_id.into(),
                kind: RequestKind::Operation,
            }))
            .to_string();
        }
        replies::error(
            ErrorCode::RequestNotFound,
            format!("No active request named {request_id}"),
        )
        .to_string()
    }
}

#[zbus::interface(name = "org.laufan.AppDaemon2")]
impl AppDaemon {
    async fn call(
        &self,
        method: &str,
        params_json: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> String {
        self.call_owned(
            method,
            params_json,
            header.sender().map(ToString::to_string),
        )
        .await
    }

    async fn subscribe(
        &self,
        streams: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> String {
        let owner = header.sender().map(ToString::to_string);
        let watched = owner.clone();
        let monitor = self.subscriptions.owner_monitor(emitter.connection());
        self.subscribe_owned(
            streams,
            owner,
            directed_emitter(&emitter, &header).into(),
            async move {
                if let Some(owner) = watched {
                    let _ = monitor.wait(&owner).await;
                } else {
                    std::future::pending::<()>().await;
                }
            },
        )
        .await
    }

    async fn cancel(&self, request_id: &str, #[zbus(header)] header: Header<'_>) -> String {
        self.cancel_owned(request_id, header.sender().map(|s| s.as_str()))
            .await
    }

    #[zbus(signal)]
    async fn event(emitter: &SignalEmitter<'_>, stream: &str, event_json: &str)
    -> zbus::Result<()>;
}

/// What a subscription asked for.
#[derive(Clone, Copy)]
struct Selected {
    applications: bool,
    windows: bool,
    operation: bool,
    catalog: bool,
    persistence: bool,
    resources: bool,
}

fn selected_streams(streams: &[String]) -> Result<Selected, &str> {
    if let Some(stream) = streams
        .iter()
        .find(|stream| !app_api::STREAMS.contains(&stream.as_str()))
    {
        return Err(stream);
    }
    let has = |name: &str| streams.iter().any(|value| value == name);
    Ok(Selected {
        applications: has(stream::APPLICATIONS),
        windows: has(stream::WINDOWS),
        operation: has(stream::OPERATION),
        catalog: has(stream::CATALOG),
        persistence: has(stream::PERSISTENCE),
        resources: has(stream::RESOURCES),
    })
}

async fn forward_events(
    applications: Arc<ApplicationService>,
    mut changes: broadcast::Receiver<StateRevision>,
    mut operations: broadcast::Receiver<crate::model::OperationResult>,
    emitter: EventEmitter<'static>,
    subscription_id: String,
    selected: Selected,
    owner: Option<String>,
) {
    // The state as it is now counts as a change: whoever subscribes hears it at once.
    let mut persistence = applications.subscribe_persistence();
    persistence.mark_changed();
    // Whoever holds this counts as watching. It goes with this task: when the subscription
    // is cancelled, when the connection ends, and when the daemon does.
    let mut readings = selected.resources.then(|| applications.watch_resources());
    let mut previous = applications.revisions().await;
    for (stream, enabled) in [
        (stream::APPLICATIONS, selected.applications),
        (stream::WINDOWS, selected.windows),
        (stream::OPERATION, selected.operation),
        (stream::CATALOG, selected.catalog),
        (stream::PERSISTENCE, selected.persistence),
        (stream::RESOURCES, selected.resources),
    ] {
        if enabled {
            emit(
                &emitter,
                Event::subscribed(stream, &subscription_id, revisions(previous)),
            )
            .await;
        }
    }
    loop {
        tokio::select! {
            state = changes.recv() => {
                let current = match state {
                    Ok(current) => current,
                    Err(broadcast::error::RecvError::Lagged(_)) => applications.revisions().await,
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                for (stream, revision) in revision_changes(selected, previous, current) {
                    emit(
                        &emitter,
                        Event::changed(stream, &subscription_id, revision),
                    )
                    .await;
                }
                previous = current;
            }
            changed = persistence.changed(), if selected.persistence => {
                if changed.is_err() {
                    return;
                }
                let data = PersistenceData {
                    persistence: persistence.borrow_and_update().clone(),
                };
                emit(&emitter, Event::persistence(&subscription_id, data)).await;
            }
            reading = next_reading(&mut readings) => {
                emit(
                    &emitter,
                    Event::changed(stream::RESOURCES, &subscription_id, reading),
                )
                .await;
            }
            operation = operations.recv(), if selected.operation => {
                match operation {
                    Ok(operation) => {
                        // Subscription visibility follows the same ownership gate as status.
                        if applications.operation_status_owned(&operation.id, owner.as_deref()).await.is_some() {
                            emit(&emitter, Event::operation(&subscription_id, &operation)).await;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(count)) => {
                        tracing::warn!(count, "application operation subscriber lagged");
                        emit(&emitter, Event::operation_gap(&subscription_id, count)).await;
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
    }
}

/// The number of the next reading. Never, for a subscription that does not watch.
async fn next_reading(readings: &mut Option<watch::Receiver<u64>>) -> u64 {
    if let Some(readings) = readings
        && readings.changed().await.is_ok()
    {
        return *readings.borrow_and_update();
    }
    std::future::pending().await
}

fn revisions(state: StateRevision) -> SubscribedData {
    SubscribedData {
        catalog_revision: state.catalog,
        window_revision: state.windows,
        settings_revision: state.settings,
        runtime_revision: state.runtime,
    }
}

async fn emit(emitter: &EventEmitter<'_>, event: Event<'_>) {
    let stream = event.stream.clone().into_owned();
    if let Err(error) = emitter.emit(INTERFACE, &stream, event.into_value()).await {
        tracing::warn!(%stream, %error, "app-api event could not be emitted");
    }
}

fn revision_changes(
    selected: Selected,
    previous: StateRevision,
    current: StateRevision,
) -> impl Iterator<Item = (&'static str, u64)> {
    [
        (
            selected.catalog
                && (current.catalog != previous.catalog || current.settings != previous.settings),
            stream::CATALOG,
            current.catalog ^ current.settings,
        ),
        (
            selected.applications
                && (current.catalog != previous.catalog
                    || current.settings != previous.settings
                    || current.runtime != previous.runtime),
            stream::APPLICATIONS,
            current.catalog ^ current.settings ^ current.runtime,
        ),
        (
            selected.windows && current.windows != previous.windows,
            stream::WINDOWS,
            current.windows,
        ),
    ]
    .into_iter()
    .filter_map(|(changed, stream, revision)| changed.then_some((stream, revision)))
}

/// Runs until `stop` is ready and everything is put away, or until it fails: the bus or
/// the socket cannot be had, or the compositor session is gone.
///
/// It answers on the bus before old launches are recovered, so `stop` must already be
/// watching when it is passed in. Only one can run in a process: the connection to the
/// compositor belongs to the process.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    let runtime_dir = config.runtime_dir.clone();
    let applications = ApplicationService::new(config).await?;
    let shutdown_applications = Arc::clone(&applications);
    let subscriptions = Arc::new(OwnedTaskRegistry::default());
    let daemon = AppDaemon {
        boundary: shelllist_daemon_tokio::ServiceBoundary::new(API),
        api: Arc::new(ApiService::new(Arc::clone(&applications))),
        applications,
        subscriptions: Arc::clone(&subscriptions),
    };
    let connection = connection::Builder::session()
        .name(BUS_NAME)
        .serve_at(OBJECT_PATH, daemon)
        .build()
        .await
        .context("start app-daemon D-Bus service")?;
    shutdown_applications.recover_launches().await;
    tracing::info!(
        bus_name = BUS_NAME,
        object_path = OBJECT_PATH,
        "app-daemon started"
    );
    let (close, closed) = tokio::sync::oneshot::channel();
    let mut listener = tokio::spawn(socket::listen(connection.clone(), runtime_dir, async {
        let _ = closed.await;
    }));
    let (mut result, joined) = tokio::select! {
        () = stop => (Ok(()), false),
        error = shutdown_applications.compositor_failure() => (Err(error), false),
        result = &mut listener => (result.context("join app socket listener").and_then(|r| r), true),
    };
    let _ = close.send(());
    if !joined {
        result = result.and(
            listener
                .await
                .context("join app socket shutdown")
                .and_then(|r| r),
        );
    }
    subscriptions.shutdown().await;
    shutdown_applications.shutdown().await;
    result
}
