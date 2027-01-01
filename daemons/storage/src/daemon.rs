// The daemon from its start to its end.
use crate::{
    api::StorageDaemon,
    model::Config,
    service::{Pace, Storage},
};
use anyhow::{Result, bail};
use shelllist_daemon_core::api::Daemon as _;
use shelllist_daemon_tokio::frames::{FrameLimits, FrameListener};
use std::{path::Path, sync::Arc};

/// Runs until `stop` is ready and the last cleanup is done, or until it fails: the socket
/// or the state belongs to another daemon.
pub async fn run(config: Config, runtime_dir: &Path, stop: impl Future<Output = ()>) -> Result<()> {
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = FrameListener::bind(runtime_dir, storage_api::StorageDaemon::SOCKET).await?;
    serve(listener, Storage::new(config)?, stop).await
}
pub(crate) async fn serve(
    listener: FrameListener,
    storage: Arc<Storage>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    tracing::info!(socket = %listener.path().display(), "storage-daemon started");
    let daemon = Arc::new(StorageDaemon {
        storage: Arc::clone(&storage),
    });
    let stop = async {
        stop.await;
        // At once, and not when the last answer is written: what is under way takes a
        // moment to end.
        storage.end();
    };
    let served = tokio::select! {
        served = listener.serve(daemon, FrameLimits::default(), stop) => served,
        () = storage.keep(Pace::default()) => Ok(()),
        // Nothing can end it but the end of this process, and until then nobody could
        // measure or clean anything.
        () = storage.stuck() => bail!("what goes on does not end; the daemon does instead"),
    };
    storage.end();
    storage.idle().await;
    // A daemon that failed comes back. That is not the end of the session.
    served?;
    Ok(tokio::task::spawn_blocking(move || storage.clean_at_the_end()).await?)
}
