use std::{collections::HashSet, sync::Arc};

use anyhow::{Context, Result};
use bt_api::{
    API, BUS_NAME, OBJECT_PATH,
    replies::{Cancelled, ErrorCode, Refusal, RequestKind, answer, refused, success},
};
use shelllist_daemon_tokio::OwnedTaskRegistry;
use tokio::sync::{Mutex, broadcast, watch};
use zbus::{connection, message::Header, object_server::SignalEmitter};

use crate::{backend::BluetoothBackend, pairing::PairingBroker};

mod audio;
mod fixture;
mod obex;
mod operation;
mod published;
mod requests;
mod scan;
mod socket;
mod subscription;

/// Offline bt-api contract fixture built with the live serializers.
pub use self::fixture::contract_fixture;
use self::{
    obex::ObexCoordinator,
    operation::OperationCoordinator,
    published::Published,
    scan::ScanCoordinator,
    subscription::{SharedAudio, SharedSnapshot},
};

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
    ) -> String {
        let admitted =
            match self
                .boundary
                .call(header.sender().map(|s| s.as_str()), method, params_json)
            {
                Ok(admitted) => admitted,
                Err(response) => return response,
            };
        tracing::info!(%method, "D-Bus request received");
        let owner = header.sender().map(|sender| sender.as_str());
        let response = self
            .answer_text(method, params_json, owner, Some(connection))
            .await;
        admitted.encode(&response)
    }

    async fn subscribe(
        &self,
        streams: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> String {
        let admitted = match self
            .boundary
            .subscribe(header.sender().map(|s| s.as_str()), &streams)
        {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        let Some(sender) = header.sender().map(|sender| sender.to_owned()) else {
            return refused(nameless()).to_string();
        };
        admitted.encoded(subscription::start(self, streams, sender, emitter).await)
    }

    async fn cancel(&self, request_id: &str, #[zbus(header)] header: Header<'_>) -> String {
        let admitted = match self
            .boundary
            .cancel(header.sender().map(|s| s.as_str()), request_id)
        {
            Ok(admitted) => admitted,
            Err(response) => return response,
        };
        let owner = header.sender().map(ToString::to_string);
        admitted.encoded(self.cancel_owned(request_id, owner.as_deref()).await)
    }

    #[zbus(signal)]
    async fn event(emitter: &SignalEmitter<'_>, stream: &str, event_json: &str)
    -> zbus::Result<()>;
}

fn nameless() -> Refusal {
    Refusal::new(
        ErrorCode::SubscriptionUnavailable,
        "D-Bus caller identity is unavailable",
    )
}

/// Export the session service and run until shutdown is requested.
/// Returns an error if service registration or monitor startup fails.
pub async fn run(
    backend: Arc<dyn BluetoothBackend>,
    pairing: Arc<PairingBroker>,
    shutdown: shelllist_daemon_tokio::Shutdown,
) -> Result<()> {
    let mut changes = backend.subscribe_changes();
    let (snapshots, _) = watch::channel(Published::new(SharedSnapshot::Loading));

    let (audio_events, _) = broadcast::channel(32);
    let operations = OperationCoordinator::new(Arc::clone(&backend));
    let scans = ScanCoordinator::new(Arc::clone(&backend));
    let obex = ObexCoordinator::new(Arc::clone(&backend));
    audio::start_monitor(audio_events.clone())?;
    let mut audio_changes = audio_events.subscribe();
    let (audio_snapshots, _) = watch::channel(Published::new(subscription::audio_loading()));
    let subscriptions = Arc::new(OwnedTaskRegistry::default());
    let tasks = Arc::new(shelllist_daemon_tokio::TaskGroup::default());
    let connection = connection::Builder::session()
        .name(BUS_NAME)
        .serve_at(
            OBJECT_PATH,
            BluetoothDaemon {
                boundary: shelllist_daemon_tokio::ServiceBoundary::new(API),
                backend: Arc::clone(&backend),
                pairing: Arc::clone(&pairing),
                subscriptions: Arc::clone(&subscriptions),
                scan_owner_watches: Arc::new(Mutex::new(HashSet::new())),
                tasks: Arc::clone(&tasks),
                operations,
                scans,
                snapshots: snapshots.clone(),
                audio_snapshots: audio_snapshots.clone(),
                obex: Arc::clone(&obex),
            },
        )
        .serve_at(obex::AGENT_PATH, obex.agent())
        .build()
        .await
        .context("start bt-daemon D-Bus service")?;
    // The daemon owns this connection even when the optional OBEX agent is disabled.
    // Moving its last handle into activate() releases our bus name on that path.
    obex.activate(connection.clone()).await;

    // Claim the service name before probing BlueZ or PipeWire. Clients can
    // connect immediately and observe a typed loading state while snapshots
    // are populated in the background.
    tasks.spawn("bluetooth-snapshots", async move {
        Published::update(&snapshots, backend.snapshot().await.into());
        while crate::task::next_change(&mut changes, std::time::Duration::from_millis(80)).await {
            Published::update(&snapshots, backend.snapshot().await.into());
        }
    });
    tasks.spawn("bluetooth-audio-snapshots", async move {
        Published::update(&audio_snapshots, audio::snapshot(&pairing).await);
        while crate::task::next_change(&mut audio_changes, std::time::Duration::from_millis(150))
            .await
        {
            Published::update(&audio_snapshots, audio::snapshot(&pairing).await);
        }
    });
    tracing::info!(
        bus_name = BUS_NAME,
        object_path = OBJECT_PATH,
        "bt-daemon started"
    );
    let (socket_stop, stopped) = tokio::sync::oneshot::channel();
    let mut socket_task = tokio::spawn(socket::listen(connection.clone(), async {
        let _ = stopped.await;
    }));
    let (mut result, joined) = tokio::select! {
        () = shutdown.wait() => (Ok(()), false),
        result = &mut socket_task => (result.context("join Bluetooth socket listener").and_then(|result| result), true),
    };
    let _ = socket_stop.send(());
    if !joined {
        result = result.and(
            socket_task
                .await
                .context("join Bluetooth socket shutdown")
                .and_then(|result| result),
        );
    }
    subscriptions.shutdown().await;
    tasks.shutdown().await;
    drop(connection);
    result
}

#[cfg(test)]
mod tests;
