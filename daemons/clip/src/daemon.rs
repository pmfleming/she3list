//! The door of the daemon: its socket, and its life from opening the history to closing it.
use std::{future::Future, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, NotDone, Refused, Unknown},
};
use shelllist_daemon_tokio::{
    TaskGroup,
    frames::{Caller, FrameLimits, FrameListener},
};
use tokio::{
    sync::{Semaphore, oneshot, watch},
    time::{Instant, sleep_until, timeout_at},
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

// The end of the daemon, each from the moment that it is told. Whatever hangs, the last of
// them comes before systemd kills the daemon, which is after 30 seconds.

/// The callers wait for the capture until then. What was copied last may still be read and
/// recorded while they are answered: a program, a compositor or a disk that is slow holds the
/// capture too.
const CAPTURE_IS_FIRST: Duration = Duration::from_secs(3);
/// What is being copied has come by then, or is given up. It is less than the capture has, as
/// it is written after that.
const LAST_COPIES_HAVE: Duration = Duration::from_secs(13);
/// Whoever only asks is refused then.
const QUESTIONS_HAVE: Duration = Duration::from_secs(3);
/// Whoever waits for a change is told then that nobody knows how it ends.
const WORK_HAS: Duration = Duration::from_secs(14);
/// The answers are written by then, after which nobody is connected any more.
const ANSWERS_HAVE: Duration = Duration::from_secs(1);
/// What a caller leaves behind is released by then, and otherwise goes on beside the rest.
const RELEASE_HAS: Duration = Duration::from_secs(1);
/// The history is closed then, whoever still holds it.
const HISTORY_IS_HELD: Duration = Duration::from_secs(20);
/// And then the daemon goes, closed or not. The next start recovers what was written.
const LEAVES: Duration = Duration::from_secs(26);
/// More calls than there can be at once.
const CALLS: u32 = 1024;

/// The daemon as its callers meet it.
pub struct ClipDaemon {
    api: Arc<ApiService>,
    /// Every call has one of its [`CALLS`] places. Closed when the daemon has ended them all.
    calls: Semaphore,
    ending: Arc<Ending>,
}

/// When the daemon was told to end.
#[derive(Default)]
struct Ending(watch::Sender<Option<Instant>>);

impl Ending {
    /// Only the first time counts.
    fn begin(&self) {
        self.0.send_if_modified(|told| {
            let first = told.is_none();
            told.get_or_insert_with(Instant::now);
            first
        });
    }

    /// So long after that, or from now if nobody has told it.
    fn after(&self, long: Duration) -> Instant {
        self.0.borrow().unwrap_or_else(Instant::now) + long
    }

    async fn told(&self) {
        let _ = self.0.subscribe().wait_for(Option::is_some).await;
    }

    async fn reached(&self, long: Duration) {
        self.told().await;
        sleep_until(self.after(long)).await;
    }
}

shelllist_daemon_tokio::serve_tables! {
    service: ClipDaemon;
    daemon: clip_api::ClipDaemon;
    tables: [clip_api::clipboard];
    enter: entered;
    gone: release;
}

impl ClipDaemon {
    fn new(api: Arc<ApiService>, ending: Arc<Ending>) -> Self {
        Self {
            api,
            calls: Semaphore::new(CALLS as usize),
            ending,
        }
    }

    /// The end waits for whoever has one of these, also when nobody waits for the answer.
    async fn entered(&self) -> Option<impl Sized> {
        self.calls.acquire().await.ok()
    }

    /// Waits until nobody waits for an answer any more, but not for longer than `until`, and
    /// nothing begins after that.
    async fn finish_calls(&self, until: Instant) {
        let _ = timeout_at(until, self.calls.acquire_many(CALLS)).await;
        self.calls.close();
    }

    /// For what changes nothing. The end of the daemon does not wait for it as long as for a
    /// change.
    async fn asked<T, E>(&self, answer: impl Future<Output = Answer<T, E>>) -> Answer<T, E> {
        tokio::select! {
            biased;
            answer = answer => answer,
            () = self.ending.reached(QUESTIONS_HAVE) => Err(Refused::NotDone(NotDone::Stopping)),
        }
    }

    /// For what changes something. It is not broken off, but at the end of the daemon nobody is
    /// left to say how it has ended.
    async fn done<T, E>(&self, answer: impl Future<Output = Answer<T, E>>) -> Answer<T, E> {
        tokio::select! {
            biased;
            answer = answer => answer,
            () = self.ending.reached(WORK_HAS) => {
                tracing::error!("clip-daemon ends before all its work is done");
                Err(Refused::Unknown(Unknown::Late))
            }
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
/// It is back within half a minute after `stop`, also when something hangs, such as the
/// compositor: then with an error, and with threads that still wait for it. They end with the
/// process, if the runtime is not made to wait for them.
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
    let ending = Arc::new(Ending::default());
    let result = serve(api, listener, ending.clone(), stop, async move {
        anyhow::anyhow!(
            "{}; restarting to recover clipboard history",
            recovery.await
        )
    })
    .await;
    janitor.abort();
    // Backend shutdown fences operations, drains accepted work, checkpoints,
    // and releases the database. Capture has stopped, or has had its time.
    let drained = backend
        .shutdown_by(ending.after(HISTORY_IS_HELD), ending.after(LEAVES))
        .await
        .map_err(anyhow::Error::from);
    result.and(drained)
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
    let ending = Arc::new(Ending::default());
    let result = serve(api, listener, ending.clone(), stop, std::future::pending());
    let result = result.await;
    let drained = backend.shutdown_by(ending.after(HISTORY_IS_HELD), ending.after(LEAVES));
    result.and(drained.await.map_err(Into::into))
}

/// With another history and another recording, for tests.
pub async fn run_with_capture(
    config: Config,
    backend: Arc<dyn ClipboardBackend>,
    capture: Arc<dyn CaptureControl>,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let listener = bind(config.runtime_dir).await?;
    let api = ApiService::with_capture(backend, config.recording, capture);
    let ending = Arc::default();
    let result = serve(
        Arc::new(api),
        listener,
        ending,
        stop,
        std::future::pending(),
    );
    result.await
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
    ending: Arc<Ending>,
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
    let (say, capture_has_stopped) = oneshot::channel();
    let daemon = Arc::new(ClipDaemon::new(api.clone(), ending.clone()));
    let limits = FrameLimits {
        closing: WORK_HAS + ANSWERS_HAVE,
        cleanup: RELEASE_HAS,
        ..FrameLimits::default()
    };
    let serving = async {
        let served = listener.serve(daemon.clone(), limits, async {
            tokio::select! {
                () = stop => {}
                error = failure => {
                    tracing::error!(%error, "clip-daemon is stopping after a capture storage failure");
                    failed = Err(error);
                }
            }
            ending.begin();
            // Before the callers are waited for.
            let _ = timeout_at(ending.after(CAPTURE_IS_FIRST), capture_has_stopped).await;
        });
        let served = served.await;
        // The door may also have closed by itself.
        ending.begin();
        served
    };
    // Goes on while the callers are answered, who may need the settings that it holds. It also
    // settles what capture has accepted already.
    let stopping = async {
        ending.told().await;
        let last = ending.after(WORK_HAS + ANSWERS_HAVE);
        let copies = ending.after(LAST_COPIES_HAVE).into_std();
        let stopped = timeout_at(last, api.stop_capture(copies)).await;
        let _ = say.send(());
        stopped.unwrap_or_else(|_| {
            Err(BackendError::unavailable(
                "The capture does not stop, so what was copied last may not be recorded",
            ))
        })
    };
    let (served, stopped) = tokio::join!(serving, stopping);
    // Who asked for it may be gone. The history is closed after this.
    daemon
        .finish_calls(ending.after(WORK_HAS + ANSWERS_HAVE))
        .await;
    tasks.shutdown().await;
    failed.and(stopped.map_err(Into::into)).and(served)
}
