//! The door of the daemon: its socket, and its life from opening the history to closing it.
use std::{future::Future, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, NotDone, Refused},
};
use shelllist_daemon_tokio::{
    TaskGroup,
    frames::{Caller, FrameLimits, FrameListener},
};
use tokio::{
    sync::{Semaphore, watch},
    time::{Instant, sleep, timeout_at},
};

use crate::{
    Config,
    api::ApiService,
    backend::{BackendError, BackendErrorKind, ClipboardBackend},
    capture::{CaptureControl, Controller},
    history::HistoryBackend,
    settings::SettingsManager,
};

mod handler;
mod streams;
#[cfg(test)]
mod tests;

/// So long the end waits for what is being done. systemd kills the daemon after 30 seconds, and
/// the history has to be closed by then.
const WORK_HAS: Duration = Duration::from_secs(20);
/// So long it waits for the answers to whoever only asks.
const QUESTIONS_HAVE: Duration = Duration::from_secs(3);
/// More calls than there can be at once.
const CALLS: u32 = 1024;

/// The daemon as its callers meet it.
pub struct ClipDaemon {
    api: Arc<ApiService>,
    /// Every call has one of its [`CALLS`] places. Closed when the daemon has ended them all.
    calls: Semaphore,
    /// Whether the daemon is told to end.
    ending: watch::Sender<bool>,
}

shelllist_daemon_tokio::serve_tables! {
    service: ClipDaemon;
    daemon: clip_api::ClipDaemon;
    tables: [clip_api::clipboard];
    enter: entered;
    gone: release;
}

impl ClipDaemon {
    fn new(api: Arc<ApiService>) -> Self {
        Self {
            api,
            calls: Semaphore::new(CALLS as usize),
            ending: watch::channel(false).0,
        }
    }

    /// The end waits for whoever has one of these, also when nobody waits for the answer.
    async fn entered(&self) -> Option<impl Sized> {
        self.calls.acquire().await.ok()
    }

    /// Waits until nothing is being done any more, but not for longer than `until`, and nothing
    /// begins after that.
    async fn finish_calls(&self, until: Instant) {
        if timeout_at(until, self.calls.acquire_many(CALLS))
            .await
            .is_err()
        {
            let unfinished = CALLS as usize - self.calls.available_permits();
            tracing::error!(unfinished, "clip-daemon ends before all its work is done");
        }
        self.calls.close();
    }

    /// For what changes nothing and can take long: a search, and the wait for a paste. The end
    /// of the daemon does not wait for it as long as for a change.
    async fn while_it_runs<T, E>(
        &self,
        answer: impl Future<Output = Answer<T, E>>,
    ) -> Answer<T, E> {
        let mut ending = self.ending.subscribe();
        let over = async {
            let _ = ending.wait_for(|it| *it).await;
            sleep(QUESTIONS_HAVE).await;
        };
        tokio::select! {
            biased;
            answer = answer => answer,
            () = over => Err(Refused::NotDone(NotDone::Stopping)),
        }
    }

    /// What was begun on a connection ends with it. This comes again when a call has begun
    /// something after its caller had gone.
    async fn release(&self, caller: &Caller) {
        self.api.release_owner(caller.id()).await;
    }
}

/// The whole daemon, from opening the history to closing it, on its socket. Ends in good
/// order once `stop` is ready, and with an error if the history can no longer be trusted; a
/// restart recovers it. One that is damaged at the start is left as it is, and the daemon
/// runs without.
///
/// `stop` is first looked at when the daemon answers, so it must keep a stop from before.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = bind(config.runtime_dir.clone()).await?;
    let folders = config.clone();
    let opened = tokio::task::spawn_blocking(move || HistoryBackend::open(&folders));
    let backend = match opened.await? {
        Err(damage) if damage.kind == BackendErrorKind::Damaged => {
            return run_without_history(config, listener, damage, stop).await;
        }
        opened => Arc::new(opened?),
    };
    // Opening/validating storage must finish before capture can be admitted.
    let store_backend = backend.clone();
    let store = tokio::task::spawn_blocking(move || store_backend.store()).await??;
    let capture = Arc::new(Controller::new(backend.clone()));
    let recovery = capture.recovery_required();
    let settings = SettingsManager::with_store(config.recording, capture.clone(), store);
    let api = Arc::new(ApiService::with_settings(backend.clone(), settings));
    let janitor = tokio::spawn(backend.as_ref().clone().maintain_artifacts());
    // An uncertain capture commit latches capture for this process. Shut down
    // through the normal path and fail, so `Restart=on-failure` brings capture
    // back after startup storage recovery instead of leaving it off until re-login.
    let result = serve(api, listener, stop, async move {
        anyhow::anyhow!(
            "{}; restarting to recover clipboard history",
            recovery.await
        )
    })
    .await;
    janitor.abort();
    let stopped = CaptureControl::shutdown(capture.as_ref())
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
    listener: FrameListener,
    damage: BackendError,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let backend = Arc::new(HistoryBackend::without_history(&config, &damage));
    let reason = backend.store().err().unwrap_or(damage);
    tracing::error!(%reason, "clip-daemon starts without a history");
    let settings = SettingsManager::without_history(config.recording, reason);
    let api = Arc::new(ApiService::with_settings(backend.clone(), settings));
    let result = serve(api, listener, stop, std::future::pending()).await;
    result.and(backend.shutdown().await.map_err(Into::into))
}

/// With another history and another recording, for tests.
pub async fn run_with_capture(
    config: Config,
    backend: Arc<dyn ClipboardBackend>,
    capture: Arc<dyn CaptureControl>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let listener = bind(config.runtime_dir).await?;
    let api = ApiService::with_capture(backend, config.recording, capture.clone());
    let result = serve(Arc::new(api), listener, stop, std::future::pending()).await;
    let shutdown = capture.shutdown().await.map_err(anyhow::Error::msg);
    result.and(shutdown)
}

async fn bind(runtime_dir: Option<PathBuf>) -> Result<FrameListener> {
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the clip socket")?;
    FrameListener::bind(&runtime_dir, clip_api::ClipDaemon::SOCKET).await
}

/// Serves until `stop`, or until `failure`, which ends the service with that error after the
/// normal teardown.
async fn serve(
    api: Arc<ApiService>,
    listener: FrameListener,
    stop: impl Future<Output = ()>,
    failure: impl Future<Output = anyhow::Error>,
) -> Result<()> {
    api.initialize().await;
    let tasks = TaskGroup::default();
    let (observed, events) = (api.clone(), api.operation_events());
    tasks.spawn("clipboard-operations", async move {
        observed.observe_operations(events).await;
    });
    tasks.spawn("clipboard-history", streams::observe_history(api.clone()));
    let observed = api.clone();
    tasks.spawn("clipboard-drops", async move {
        observed.observe_drops().await;
    });
    tracing::info!(socket = %listener.path().display(), "clip-daemon started");
    let mut failed = Ok(());
    let mut stopped = None;
    let mut ending = Instant::now();
    let daemon = Arc::new(ClipDaemon::new(api.clone()));
    let limits = FrameLimits {
        closing: WORK_HAS,
        ..FrameLimits::default()
    };
    let served = listener
        .serve(daemon.clone(), limits, async {
            tokio::select! {
                () = stop => {}
                error = failure => {
                    tracing::error!(%error, "clip-daemon is stopping after a capture storage failure");
                    failed = Err(error);
                }
            }
            ending = Instant::now();
            daemon.ending.send_replace(true);
            // Before the callers are waited for. This barrier also settles what capture has
            // accepted already.
            stopped = Some(api.stop_capture().await);
        })
        .await;
    let stopped = match stopped {
        Some(stopped) => stopped,
        None => api.stop_capture().await,
    };
    // Who asked for it may be gone. The history is closed after this.
    daemon.finish_calls(ending + WORK_HAS).await;
    tasks.shutdown().await;
    failed.and(stopped.map_err(Into::into)).and(served)
}
