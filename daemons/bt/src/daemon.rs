//! The daemon around its parts: how it begins, its door, and how it ends.
use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use bt_api::{
    audio::{Sound, SoundSeen},
    model::{Bluetooth, Seen},
};
use shelllist_daemon_tokio::frames::{Caller, FrameLimits, FrameListener};
use tokio::sync::{broadcast, watch};
use zbus::connection;

use crate::{
    Config,
    backend::BluetoothBackend,
    keyring::Keyring,
    pairing::PairingBroker,
    task::{Stopping, within},
};

mod api;
mod audio;
mod obex;
mod operation;
mod run;
mod scan;

pub use self::run::run;
use self::{obex::ObexCoordinator, operation::OperationCoordinator, scan::ScanCoordinator};

/// How long the session bus may take to let the daemon in.
const BUS_LIMIT: Duration = Duration::from_secs(10);
/// How long the end of the daemon waits for what takes no time, unless something is wrong.
const QUICK: Duration = Duration::from_secs(1);
/// The same for what callers have left: BlueZ or obexd may have to be told.
const SOCKET_LIMIT: Duration = Duration::from_secs(3);
/// The same for all that runs in the daemon, side by side.
const WORK_LIMIT: Duration = Duration::from_secs(3);

shelllist_daemon_tokio::serve_tables! {
    service: BluetoothDaemon;
    daemon: bt_api::BtDaemon;
    tables: [bt_api::bluetooth];
    enter: entered;
    gone: release;
}

/// The daemon as its callers meet it.
struct BluetoothDaemon {
    backend: Arc<dyn BluetoothBackend>,
    pairing: Arc<PairingBroker>,
    operations: Arc<OperationCoordinator>,
    scans: ScanCoordinator,
    obex: Arc<ObexCoordinator>,
    keyring: Arc<Keyring>,
    bluetooth: watch::Sender<Bluetooth>,
    sound: watch::Sender<Sound>,
    /// The daemon stops. From then on nothing new begins.
    stopping: Stopping,
    /// It has waited long enough for the end of what callers have left.
    leaving: Stopping,
}

impl BluetoothDaemon {
    fn new(
        backend: Arc<dyn BluetoothBackend>,
        pairing: Arc<PairingBroker>,
        keyring: Arc<Keyring>,
        config: &Config,
        stopping: Stopping,
    ) -> Self {
        Self {
            operations: OperationCoordinator::new(Arc::clone(&backend), stopping.clone()),
            scans: ScanCoordinator::new(Arc::clone(&backend)),
            obex: ObexCoordinator::new(Arc::clone(&backend), config, stopping.clone()),
            bluetooth: watch::Sender::new(Bluetooth {
                revision: 1,
                seen: Seen::Loading,
            }),
            sound: watch::Sender::new(Sound {
                revision: 1,
                seen: SoundSeen::Loading,
            }),
            leaving: Stopping::default(),
            backend,
            pairing,
            keyring,
            stopping,
        }
    }

    /// The end waits for whoever has one of these, also when nobody waits for the answer.
    async fn entered(&self) -> Option<impl Sized> {
        self.stopping.enter()
    }

    /// What a caller began ends with its connection.
    async fn release(&self, caller: &Caller) {
        let released = async {
            self.operations.cancel_owner(caller.id()).await;
            self.obex.outgoing.cancel_owner(caller.id());
            self.scans.stop_owner(caller.id()).await;
        };
        // The daemon still does this while it stops, but not for as long as it takes.
        self.leaving.unless(released).await;
    }

    /// Reads the devices, and tells whoever watches if something is different.
    async fn look(&self) {
        let (seen, why) = match self.backend.snapshot().await {
            Ok(snapshot) => (Seen::There(Arc::new(snapshot)), None),
            Err(error) => (Seen::Away, Some(error)),
        };
        let told = self.bluetooth.send_if_modified(|now| {
            let other = now.seen != seen;
            if other {
                now.revision += 1;
                now.seen = seen;
            }
            other
        });
        if told && let Some(error) = why {
            tracing::warn!(error = %format!("{error:#}"), "the devices are not known");
        }
    }

    /// The same for the sound.
    async fn listen(&self) {
        let seen = audio::seen(&self.pairing).await;
        self.sound.send_if_modified(|now| {
            let other = now.seen != seen;
            if other {
                now.revision += 1;
                now.seen = seen;
            }
            other
        });
    }
}

/// For obexd, which asks the daemon about files there, and for the keyring. The daemon has no
/// name on it.
async fn connect(obex: &ObexCoordinator) -> Result<zbus::Connection> {
    let mut connection = connection::Builder::session();
    if let Some(agent) = obex.agent() {
        connection = connection.serve_at(obex::AGENT_PATH, agent);
    }
    tokio::time::timeout(BUS_LIMIT, connection.build())
        .await
        .context("the session bus does not answer")
        .and_then(|connection| Ok(connection?))
        .context("connect to the session bus")
}

/// Serves the socket until `stop`, which also ends a start that still waits for others.
/// The daemon is `stopping` then, and with it all work ends.
async fn serve(
    listener: FrameListener,
    daemon: Arc<BluetoothDaemon>,
    mut stop: run::Stop,
    left: &mut run::Left,
) -> Result<()> {
    let stopping = daemon.stopping.clone();
    let keyring = Arc::clone(&daemon.keyring);
    let mut changes = daemon.backend.subscribe_changes();
    let (audio_events, mut audio_changes) = broadcast::channel(32);
    let tasks = Arc::new(shelllist_daemon_tokio::TaskGroup::default());
    left.watch("the daemon", &daemon);
    left.watch("the files", &daemon.obex);
    left.watch("the files that come in", &daemon.obex.incoming);
    left.watch("the operations", &daemon.operations);
    left.watch("the keyring", &keyring);
    left.watch("the tasks", &tasks);

    let connection = tokio::select! {
        biased;
        () = &mut stop => return Ok(()),
        connection = connect(&daemon.obex) => connection?,
    };
    // Only now, so that a start that fails does not leave its thread behind.
    let audio_monitor = audio::Monitor::start(audio_events)?;

    let mut works = std::pin::pin!(async {
        let active = daemon.obex.activate(connection.clone());
        if stopping.unless(active).await.is_none() {
            return Ok(());
        }
        // Callers need not wait for BlueZ, PipeWire or the keyring: until these have answered,
        // the state says that it is loading.
        let (looking, listening) = (Arc::clone(&daemon), Arc::clone(&daemon));
        tasks.spawn("bluetooth-snapshots", async move {
            looking.look().await;
            while crate::task::next_change(&mut changes, Duration::from_millis(80)).await {
                looking.look().await;
            }
        });
        tasks.spawn("bluetooth-audio-snapshots", async move {
            listening.listen().await;
            while crate::task::next_change(&mut audio_changes, Duration::from_millis(150)).await {
                listening.listen().await;
            }
        });
        let (watched, bus) = (Arc::clone(&keyring), connection.clone());
        tasks.spawn("keyring", async move { watched.watch(bus).await });
        tracing::info!(socket = %listener.path().display(), "bt-daemon started");
        let stop = stopping.clone();
        let stop = async move { stop.begun().await };
        let served = listener.serve(Arc::clone(&daemon), FrameLimits::default(), stop);
        tokio::spawn(served)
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
    // First nobody can ask for more, and the calls that are still being answered end. The
    // operations end too, and what the daemon does with BlueZ by itself.
    stopping.begin();
    // The window of the keyring would stay without the daemon, and with nobody who waits for it.
    within(QUICK, "the window of the keyring", keyring.has_no_window()).await;
    // Not dropped but closed: what is exported on it holds it too.
    let closed = within(QUICK, "the session bus", connection.clone().close()).await;
    if let Some(Err(error)) = closed {
        tracing::warn!(%error, "could not close the session bus connection");
    }
    // Then the daemon ends what the callers leave.
    let result = match ended {
        Some(result) => result,
        None => {
            let left = within(SOCKET_LIMIT, "what callers have left", &mut works).await;
            daemon.leaving.begin();
            let left = match left {
                Some(result) => Some(result),
                None => within(QUICK, "the socket", works).await,
            };
            lost.and(left.unwrap_or(Ok(())))
        }
    };
    // Only now the rest: a call must not find one half of the daemon without the other.
    within(QUICK, "the calls", async {
        daemon.leaving.stop().await;
        stopping.stop().await;
    })
    .await;
    if daemon.obex.agent().is_some() {
        let exported = connection.object_server();
        let removed = exported.remove::<crate::obex::ObexAgent, _>(obex::AGENT_PATH);
        let _ = within(QUICK, "the agent on the bus", removed).await;
    }
    // Those that have a farewell of their own to say wait for that no longer than a second.
    tokio::join!(
        within(WORK_LIMIT, "the snapshots and the keyring", async {
            tasks.shutdown().await;
            keyring.close().await;
        }),
        within(WORK_LIMIT, "the files", daemon.obex.shutdown()),
        within(WORK_LIMIT, "the operations", daemon.operations.shutdown()),
        within(WORK_LIMIT, "the searches", daemon.scans.shutdown()),
        within(WORK_LIMIT, "the watch over PipeWire", audio_monitor.stop()),
    );
    result
}

#[cfg(test)]
pub(crate) mod tests;
