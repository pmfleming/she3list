//! The door of the daemon: its socket, and what goes through it besides the methods.
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use shelllist_daemon_core::api::Daemon as _;
use shelllist_daemon_tokio::BlockingLane;
use shelllist_daemon_tokio::frames::{Caller, FrameLimits, FrameListener};

use crate::Config;
use crate::api::NmDaemon;
use crate::daemon_runtime::DaemonRuntime;
use crate::error::{ErrorOperation, operation_result};

#[cfg(test)]
mod in_process_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod stop_tests;

const LANE_SHUTDOWN: Duration = Duration::from_secs(5);

shelllist_daemon_tokio::serve_tables! {
    service: NmDaemon;
    daemon: nm_api::NmDaemon;
    tables: [nm_api::wifi, nm_api::network, nm_api::operations];
    gone: release;
}

impl NmDaemon {
    fn new(runtime: Arc<DaemonRuntime>) -> Self {
        let tokio = tokio::runtime::Handle::current();
        Self {
            runtime,
            requests: BlockingLane::start(&tokio, "requests", 64, 8),
            controls: BlockingLane::start(&tokio, "controls", 16, 2),
        }
    }

    /// Ends what was begun on the connection.
    async fn release(&self, caller: &Caller) {
        self.runtime.drop_owner(caller.id());
    }

    /// Drains accepted requests, then the runtime they ran on.
    async fn shutdown(&self) {
        tokio::join!(
            self.requests.shutdown(LANE_SHUTDOWN),
            self.controls.shutdown(LANE_SHUTDOWN),
        );
        self.runtime.shutdown().await;
    }
}

/// The whole daemon, until `stop` is ready or it fails. It answers on its socket, and is
/// NetworkManager's agent for secrets on the system bus.
///
/// One at a time in a process: what is asked of the agent belongs to the process. Listen for
/// signals before the call, because the start can take a while.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    operation_result(ErrorOperation::Initialize, run_until(config, stop).await)
}

async fn run_until(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    let runtime_dir = config.runtime_dir.clone();
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the NM socket")?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = FrameListener::bind(&runtime_dir, nm_api::NmDaemon::SOCKET).await?;
    let tokio = tokio::runtime::Handle::current();
    let runtime = tokio::task::spawn_blocking(move || {
        DaemonRuntime::start(crate::nm::Nm::of_daemon(config)?, tokio)
    })
    .await
    .context("join NetworkManager runtime initialization")??;
    let system = CloseOnDrop(runtime.network_manager_connection());
    let daemon = Arc::new(NmDaemon::new(Arc::clone(&runtime)));
    let served = serve(listener, &daemon, &system, stop).await;
    daemon.shutdown().await;
    // Blocking calls of zbus are in its parts.
    let disposed = tokio::task::spawn_blocking(move || drop((daemon, runtime)))
        .await
        .context("join NetworkManager runtime disposal");
    // Work that is late may hold the connection for long. NetworkManager would keep the agent
    // on it, and refuse that of the next daemon.
    let _ = system.0.inner().clone().close().await;
    served.and(disposed)
}

/// The connection to the system bus, which ends with the run also when that panics or is
/// dropped. NetworkManager would keep the agent on it, and its tasks would go on.
struct CloseOnDrop(crate::sync_dbus::Connection);
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let connection = self.0.inner().clone();
        if !connection.is_closed() {
            self.0.runtime().spawn(connection.close());
        }
    }
}

/// Serves until `stop`, the end of the socket or that of the system bus. What watches
/// NetworkManager is no task of its own, so it ends with this function in every way, also by
/// a panic, and holds nothing after it.
async fn serve(
    listener: FrameListener,
    daemon: &Arc<NmDaemon>,
    system: &CloseOnDrop,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    crate::daemon_secret::export(&daemon.runtime).await?;
    tracing::info!(socket = %listener.path().display(), "nm-daemon started");
    tokio::select! {
        result = listen_until(listener, daemon, system, stop) => result,
        never = crate::daemon_secret::watch_network_manager(Arc::clone(&daemon.runtime)) => match never {},
    }
}

async fn listen_until(
    listener: FrameListener,
    daemon: &Arc<NmDaemon>,
    system: &CloseOnDrop,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let (socket_stop, stopped) = tokio::sync::oneshot::channel();
    let mut socket =
        tokio::spawn(
            listener.serve(Arc::clone(daemon), FrameLimits::default(), async {
                let _ = stopped.await;
            }),
        );
    let ended = tokio::select! {
        () = stop => Ok(()),
        // The connection does not come back by itself. The next start makes a new one; without
        // it this daemon would go on without a NetworkManager.
        () = system.0.inner().closed() => Err(anyhow!("the connection to the system bus is lost")),
        result = &mut socket => {
            return result.context("join NM socket listener").and_then(|result| result);
        }
    };
    let _ = socket_stop.send(());
    let closed = socket
        .await
        .context("join NM socket shutdown")
        .and_then(|result| result);
    ended.and(closed)
}
