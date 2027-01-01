use std::{collections::HashSet, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use bt_api::{
    API, BUS_NAME, OBJECT_PATH,
    replies::{Cancelled, ErrorCode, Refusal, RequestKind, answer, refused, success},
};
use shelllist_daemon_tokio::OwnedTaskRegistry;
use tokio::sync::{Mutex, broadcast, watch};
use zbus::{connection, fdo, message::Header, object_server::SignalEmitter};

use crate::{
    Config,
    backend::BluetoothBackend,
    pairing::PairingBroker,
    task::{Stopping, within},
};

mod audio;
mod fixture;
mod obex;
mod operation;
mod published;
mod requests;
mod run;
mod scan;
mod socket;
mod subscription;

/// Offline bt-api contract fixture built with the live serializers.
pub use self::fixture::contract_fixture;
pub use self::run::run;
use self::{
    obex::ObexCoordinator,
    operation::OperationCoordinator,
    published::Published,
    scan::ScanCoordinator,
    subscription::{SharedAudio, SharedSnapshot},
};

/// How long the session bus may take to let the daemon in.
const BUS_LIMIT: Duration = Duration::from_secs(10);
/// How long the end of the daemon waits for what takes no time, unless something is wrong.
const QUICK: Duration = Duration::from_secs(1);
/// The same for what callers on the socket have left: BlueZ or obexd may have to be told.
const SOCKET_LIMIT: Duration = Duration::from_secs(3);
/// The same for all that runs in the daemon, side by side.
const WORK_LIMIT: Duration = Duration::from_secs(3);
const STOPPED: &str = "bt-daemon has stopped";
/// The owner of the scans of a caller without a name. Both the bus and the socket give one.
const NAMELESS: &str = "internal";

/// Owns request coordinators and cached snapshots shared by session-bus clients.
pub struct BluetoothDaemon {
    boundary: shelllist_daemon_tokio::ServiceBoundary,
    backend: Arc<dyn BluetoothBackend>,
    pairing: Arc<PairingBroker>,
    subscriptions: Arc<OwnedTaskRegistry>,
    scan_owner_watches: Arc<Mutex<HashSet<String>>>,
    tasks: Arc<shelllist_daemon_tokio::TaskGroup>,
    operations: Arc<OperationCoordinator>,
    scans: ScanCoordinator,
    snapshots: watch::Sender<Published<SharedSnapshot>>,
    audio_snapshots: watch::Sender<Published<SharedAudio>>,
    obex: Arc<ObexCoordinator>,
    /// The daemon stops. From then on nobody is answered.
    stopping: Stopping,
    /// It has waited long enough for the end of what callers on the socket have left.
    leaving: Stopping,
}

impl BluetoothDaemon {
    async fn watch_request_owner(&self, connection: &zbus::Connection, owner: String) {
        let mut watches = self.scan_owner_watches.lock().await;
        if !watches.insert(owner.clone()) {
            drop(watches);
            // A previously admitted call can register after the existing
            // loss task captured its cleanup IDs but before it removes this
            // watch entry. Reconcile that late registration, failing closed
            // if monitoring itself is unavailable.
            if !self
                .subscriptions
                .owner_monitor(connection)
                .has_owner(&owner)
                .await
                .unwrap_or(false)
            {
                self.operations.cancel_owner(&owner).await;
                self.scans.stop_owner(&owner).await;
            }
            return;
        }
        drop(watches);
        let scans = self.scans.clone();
        let operations = Arc::clone(&self.operations);
        let watches = Arc::clone(&self.scan_owner_watches);
        let monitor = self.subscriptions.owner_monitor(connection);
        self.tasks.spawn("request-owner-watch", async move {
            if let Err(error) = monitor.wait(&owner).await {
                tracing::warn!(%owner, %error, "request owner monitoring failed; cancelling owned requests");
            }
            tracing::info!(%owner, "D-Bus owner disappeared; cancelling its Bluetooth requests");
            operations.cancel_owner(&owner).await;
            scans.stop_owner(&owner).await;
            watches.lock().await.remove(&owner);
        });
    }

    async fn cancel_owned(&self, request_id: &str, owner: Option<&str>) -> String {
        tracing::info!(%request_id, "cancellation requested");
        let cancelled = |kind| {
            let cancelled = request_id.to_owned();
            success(Cancelled { cancelled, kind }).to_string()
        };
        if self.subscriptions.cancel_owned(request_id, owner).await {
            return cancelled(RequestKind::Subscription);
        }
        let scanner = owner.unwrap_or(NAMELESS);
        if self.scans.is_owned_by(request_id, scanner).await {
            let stopped = self.scans.stop_owned(Some(request_id), scanner).await;
            return answer(stopped.map(Into::into)).to_string();
        }
        if self.operations.cancel_owned(request_id, owner).await {
            return cancelled(RequestKind::Operation);
        }
        if self.obex.outgoing.cancel_owned(request_id, owner).await {
            return cancelled(RequestKind::ObexOutgoing);
        }
        if owner.is_none()
            && let Some(kind) = self.obex.cancel(request_id).await
        {
            return cancelled(kind);
        }
        tracing::warn!(%request_id, "cancellation target was not found");
        refused(Refusal::new(
            ErrorCode::RequestNotFound,
            format!("No active subscription or operation named {request_id}"),
        ))
        .to_string()
    }
}

#[zbus::interface(name = "org.laufan.BluetoothDaemon2")]
impl BluetoothDaemon {
    async fn call(
        &self,
        method: &str,
        params_json: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> fdo::Result<String> {
        let admitted =
            match self
                .boundary
                .call(header.sender().map(|s| s.as_str()), method, params_json)
            {
                Ok(admitted) => admitted,
                Err(response) => return Ok(response),
            };
        tracing::info!(%method, "D-Bus request received");
        let owner = header.sender().map(|sender| sender.as_str());
        let response = self.answer_text(method, params_json, owner, Some(connection));
        let response = self.stopping.unless(response).await;
        Ok(admitted.encode(&response.ok_or_else(stopped)?))
    }

    async fn subscribe(
        &self,
        streams: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<String> {
        let admitted = match self
            .boundary
            .subscribe(header.sender().map(|s| s.as_str()), &streams)
        {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        let Some(sender) = header.sender().map(|sender| sender.to_owned()) else {
            return Ok(refused(nameless()).to_string());
        };
        let response = subscription::start(self, streams, sender, emitter);
        let response = self.stopping.unless(response).await;
        Ok(admitted.encoded(response.ok_or_else(stopped)?))
    }

    async fn cancel(
        &self,
        request_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        let admitted = match self
            .boundary
            .cancel(header.sender().map(|s| s.as_str()), request_id)
        {
            Ok(admitted) => admitted,
            Err(response) => return Ok(response),
        };
        let owner = header.sender().map(ToString::to_string);
        let response = self.cancel_owned(request_id, owner.as_deref());
        let response = self.stopping.unless(response).await;
        Ok(admitted.encoded(response.ok_or_else(stopped)?))
    }

    #[zbus(signal)]
    async fn event(emitter: &SignalEmitter<'_>, stream: &str, event_json: &str)
    -> zbus::Result<()>;
}

fn stopped() -> fdo::Error {
    fdo::Error::Failed(STOPPED.into())
}

fn nameless() -> Refusal {
    Refusal::new(
        ErrorCode::SubscriptionUnavailable,
        "D-Bus caller identity is unavailable",
    )
}

/// Claims the name, and with it the object that answers there.
async fn connect(daemon: BluetoothDaemon) -> Result<zbus::Connection> {
    let agent = daemon.obex.agent();
    let connection = connection::Builder::session()
        .name(BUS_NAME)
        .serve_at(OBJECT_PATH, daemon)
        .serve_at(obex::AGENT_PATH, agent)
        .build();
    tokio::time::timeout(BUS_LIMIT, connection)
        .await
        .context("the session bus does not answer")
        .and_then(|connection| Ok(connection?))
        .context("start bt-daemon D-Bus service")
}

/// Export the session service and run until `stop`, which also ends a start that still
/// waits for others. `stopping` begins then, and with it the end of all work.
/// Returns an error if service registration or monitor startup fails.
async fn serve(
    backend: Arc<dyn BluetoothBackend>,
    pairing: Arc<PairingBroker>,
    config: &Config,
    mut stop: run::Stop,
    stopping: Stopping,
    left: &mut run::Left,
) -> Result<()> {
    let mut changes = backend.subscribe_changes();
    let (snapshots, _) = watch::channel(Published::new(SharedSnapshot::Loading));

    let (audio_events, _) = broadcast::channel(32);
    let operations = OperationCoordinator::new(Arc::clone(&backend), stopping.clone());
    let scans = ScanCoordinator::new(Arc::clone(&backend));
    let leaving = Stopping::default();
    let obex = ObexCoordinator::new(Arc::clone(&backend), config, stopping.clone());

    let mut audio_changes = audio_events.subscribe();
    let (audio_snapshots, _) = watch::channel(Published::new(subscription::audio_loading()));
    let subscriptions = Arc::new(OwnedTaskRegistry::default());
    let tasks = Arc::new(shelllist_daemon_tokio::TaskGroup::default());
    left.watch("the files", &obex);
    left.watch("the files that come in", &obex.incoming);
    left.watch("the operations", &operations);
    left.watch("the subscriptions", &subscriptions);
    left.watch("the tasks", &tasks);
    let daemon = BluetoothDaemon {
        boundary: shelllist_daemon_tokio::ServiceBoundary::new(API),
        backend: Arc::clone(&backend),
        pairing: Arc::clone(&pairing),
        subscriptions: Arc::clone(&subscriptions),
        scan_owner_watches: Arc::new(Mutex::new(HashSet::new())),
        tasks: Arc::clone(&tasks),
        operations: Arc::clone(&operations),
        scans: scans.clone(),
        snapshots: snapshots.clone(),
        audio_snapshots: audio_snapshots.clone(),
        obex: Arc::clone(&obex),
        stopping: stopping.clone(),
        leaving: leaving.clone(),
    };

    let connection = tokio::select! {
        biased;
        () = &mut stop => return Ok(()),
        connection = connect(daemon) => connection?,
    };
    // Only now, so that a start that fails does not leave its thread behind.
    let audio_monitor = audio::Monitor::start(audio_events)?;

    let mut works = std::pin::pin!(async {
        // The daemon owns this connection even when the optional OBEX agent is disabled.
        // Moving its last handle into activate() releases our bus name on that path.
        let active = obex.activate(connection.clone());
        if stopping.unless(active).await.is_none() {
            return Ok(());
        }
        // Claim the service name before probing BlueZ or PipeWire. Clients can
        // connect immediately and observe a typed loading state while snapshots
        // are populated in the background.
        tasks.spawn("bluetooth-snapshots", async move {
            Published::update(&snapshots, backend.snapshot().await.into());
            while crate::task::next_change(&mut changes, Duration::from_millis(80)).await {
                Published::update(&snapshots, backend.snapshot().await.into());
            }
        });
        tasks.spawn("bluetooth-audio-snapshots", async move {
            Published::update(&audio_snapshots, audio::snapshot(&pairing).await);
            while crate::task::next_change(&mut audio_changes, Duration::from_millis(150)).await {
                Published::update(&audio_snapshots, audio::snapshot(&pairing).await);
            }
        });
        tracing::info!(
            bus_name = BUS_NAME,
            object_path = OBJECT_PATH,
            "bt-daemon started"
        );
        let runtime_dir = config.runtime_dir.clone();
        tokio::spawn(socket::listen(
            connection.clone(),
            runtime_dir,
            stopping.clone(),
        ))
        .await
        .context("join Bluetooth socket listener")
        .and_then(|result| result)
    });
    let mut lost = Ok(());
    let ended = tokio::select! {
        biased;
        () = stop => None,
        () = connection.closed() => {
            lost = Err(anyhow!("the connection to the session bus is lost"));
            None
        }
        ended = &mut works => Some(ended),
    };
    // First nobody can ask for more on the bus, and the calls that are still being answered
    // end. Whoever waits there gets an error, as when the process ends. The operations end
    // too, and what the daemon does with BlueZ by itself.
    stopping.begin();
    // Not dropped but closed: what is exported on it holds it too, and with it the name.
    let closed = within(QUICK, "the session bus", connection.clone().close()).await;
    if let Some(Err(error)) = closed {
        tracing::warn!(%error, "could not close the session bus connection");
    }
    // Then the same on the socket, and there the daemon also ends what the callers leave.
    let result = match ended {
        Some(result) => result,
        None => {
            let left = within(SOCKET_LIMIT, "what callers have left", &mut works).await;
            leaving.begin();
            let left = match left {
                Some(result) => Some(result),
                None => within(QUICK, "the socket", works).await,
            };
            lost.and(left.unwrap_or(Ok(())))
        }
    };
    // Only now the rest: a call must not find one half of the daemon without the other.
    within(QUICK, "the calls", async {
        leaving.stop().await;
        stopping.stop().await;
    })
    .await;
    // It holds the connection that it is exported on, through the watch over subscribers:
    // `OwnedTaskRegistry` of the framework keeps that after its own shutdown. This can go
    // when the registry lets go of it there.
    let exported = connection.object_server();
    let removed = exported.remove::<BluetoothDaemon, _>(OBJECT_PATH);
    let _ = within(QUICK, "the object on the bus", removed).await;
    // Those that have a farewell of their own to say wait for that no longer than a second.
    tokio::join!(
        within(WORK_LIMIT, "the subscriptions", subscriptions.shutdown()),
        within(WORK_LIMIT, "the snapshots", tasks.shutdown()),
        within(WORK_LIMIT, "the files", obex.shutdown()),
        within(WORK_LIMIT, "the operations", operations.shutdown()),
        within(WORK_LIMIT, "the searches", scans.shutdown()),
        within(WORK_LIMIT, "the watch over PipeWire", audio_monitor.stop()),
    );
    result
}

#[cfg(test)]
mod tests;
