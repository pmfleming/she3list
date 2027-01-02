use std::{
    fs::File,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};

use super::{
    Admission, CaptureControl, Generation, IngestError,
    transfer::{Budget, Reservation},
};

/// After a definite storage failure, captures arriving within this window are
/// dropped unsubmitted, so a store that keeps refusing (full queue, exhausted
/// input budget) is not retried at clipboard speed.
const STORAGE_BACKOFF: Duration = Duration::from_secs(1);

/// Safe rejection returns success. `Dropped` is a definite non-commit that
/// capture survives; `Uncertain` latches capture until the owner restarts.
pub trait CaptureSink: Send + Sync + 'static {
    fn ready(&self, max_bytes: u64) -> Result<(), String>;
    /// Applied on the storage owner, not merely a local capture-state flag.
    fn set_admission(&self, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
    /// Whether what is on the clipboard at the start must not be recorded.
    fn skip_initial(&self) -> bool {
        false
    }
    fn ingest(&self, mime: &str, file: &File) -> Result<(), IngestError>;
}

/// Capture health shared by every worker that one controller starts.
pub(super) struct Health {
    dropped: watch::Sender<Option<String>>,
    /// Set once, when capture latches an uncertain storage outcome.
    recovery: watch::Sender<Option<String>>,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            dropped: watch::Sender::new(None),
            recovery: watch::Sender::new(None),
        }
    }
}

impl Health {
    fn set_dropped(&self, error: Option<String>) {
        self.dropped.send_if_modified(|dropped| {
            let other = *dropped != error;
            *dropped = error;
            other
        });
    }

    fn require_recovery(&self, error: &str) {
        self.recovery.send_if_modified(|recovery| {
            let first = recovery.is_none();
            if first {
                *recovery = Some(error.to_owned());
            }
            first
        });
    }
}

/// Submit each received capture. A definite failure drops that capture and
/// keeps going; an uncertain one has latched the gate, so stop and ask the
/// owner for the restart that runs storage recovery.
fn ingest_jobs(
    control: &Control,
    health: &Health,
    sink: &dyn CaptureSink,
    incoming: &Receiver<Job>,
    backoff: Duration,
) {
    let mut resume_at: Option<Instant> = None;
    while let Ok(job) = incoming.recv() {
        // Nothing comes after the last ones that this could hold up.
        if !control.is_finishing() && resume_at.is_some_and(|at| Instant::now() < at) {
            tracing::debug!(reason = "storage-backoff", "capture transfer dropped");
            continue;
        }
        // Errors never include clipboard bytes or the offered MIME type.
        match control
            .gate
            .submit(job.generation, || sink.ingest(&job.mime, &job.file))
        {
            Ok(None) => {}
            Ok(Some(())) => {
                resume_at = None;
                health.set_dropped(None);
            }
            Err(IngestError::Dropped(error)) => {
                if control.is_finishing() {
                    lost("the history did not take it");
                }
                tracing::warn!(%error, "clipboard capture was not stored; capture continues");
                health.set_dropped(Some(format!("Clipboard capture was not stored: {error}")));
                resume_at = Some(Instant::now() + backoff);
            }
            Err(IngestError::Uncertain(error)) => {
                tracing::error!(%error, "clipboard capture outcome is uncertain; restart required");
                health.require_recovery(&error);
                break;
            }
        }
    }
}

/// Said when the daemon ends. Until then whoever copied it sees that it is not there, and can
/// copy it again.
pub(super) fn lost(reason: &str) {
    tracing::warn!(reason, "What was copied last is not recorded");
}

pub(super) struct Job {
    pub file: File,
    pub mime: String,
    pub generation: Generation,
    pub _reservation: Reservation,
}

pub(super) struct Control {
    pub gate: Admission,
    stop: AtomicBool,
    /// Nothing new is taken, and the gate is closed when what is under way is recorded. What
    /// has not come by then is given up.
    last: OnceLock<Instant>,
    status: Mutex<Result<bool, String>>,
}

pub(super) struct Session {
    pub control: Arc<Control>,
    pub jobs: SyncSender<Job>,
    pub budget: Arc<Budget>,
    pub limit: u64,
    ready: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
}

impl Control {
    pub fn let_finish(&self, last: Instant) {
        let _ = self.last.set(last);
        self.gate.wake.signal();
    }

    /// At once, also when it was to finish.
    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.gate.close();
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Until when what is under way may come, if it is the last that is recorded.
    pub fn finishes(&self) -> Option<Instant> {
        self.last.get().copied().filter(|_| !self.is_stopped())
    }

    pub fn is_finishing(&self) -> bool {
        self.finishes().is_some()
    }

    /// Nothing is recorded after this. If that is not sure, nothing is until a restart.
    fn close(&self, sink: &dyn CaptureSink, health: &Health) -> Result<(), String> {
        self.gate.close();
        let fence = self.gate.fence();
        let admission = sink.set_admission(false);
        fence.and(admission).inspect_err(|error| {
            self.gate.uncertain.store(true, Ordering::SeqCst);
            health.require_recovery(error);
        })
    }
}

impl Session {
    pub(super) fn new(
        limit: u64,
        jobs: SyncSender<Job>,
        ready: oneshot::Sender<Result<(), String>>,
    ) -> Self {
        Self {
            control: Arc::new(Control {
                gate: Admission::default(),
                stop: AtomicBool::new(false),
                last: OnceLock::new(),
                status: Mutex::new(Err("Capture is starting".into())),
            }),
            budget: Arc::new(Budget::default()),
            ready: Mutex::new(Some(ready)),
            jobs,
            limit,
        }
    }

    pub fn stopped(&self) -> bool {
        self.control.is_stopped() || self.control.gate.admit().is_none()
    }

    pub fn report(&self, result: Result<(), String>) {
        if let Ok(mut status) = self.control.status.lock() {
            *status = result.clone().map(|()| false);
        }
        if let Ok(mut ready) = self.ready.lock()
            && let Some(ready) = ready.take()
        {
            let _ = ready.send(result);
        }
    }

    fn run(
        self: Arc<Self>,
        sink: Arc<dyn CaptureSink>,
        health: Arc<Health>,
        incoming: Receiver<Job>,
        skip_initial: bool,
    ) {
        let control = self.control.clone();
        let ingest_control = control.clone();
        let ingest = sink.clone();
        let ingest_health = health.clone();
        let sink_thread = std::thread::Builder::new()
            .name("clip-ingest".into())
            .spawn(move || {
                ingest_jobs(
                    &ingest_control,
                    &ingest_health,
                    ingest.as_ref(),
                    &incoming,
                    STORAGE_BACKOFF,
                );
            });
        let Ok(sink_thread) = sink_thread else {
            self.report(Err("Could not start capture ingest worker".into()));
            return;
        };
        self.reconnect(sink.as_ref(), &health, skip_initial);
        // Control has no sender: dropping the session disconnects and drains the
        // queue even while Worker retains control for the final submission fence.
        drop(self);
        let _ = sink_thread.join();
        // What waited in the queue is recorded if the gate is still open. Also closes SQL
        // admission when stop raced with initial startup.
        let _ = control.close(sink.as_ref(), &health);
    }

    fn reconnect(
        self: &Arc<Self>,
        sink: &dyn CaptureSink,
        health: &Health,
        mut skip_initial: bool,
    ) {
        skip_initial |= sink.skip_initial();
        let mut backoff = Duration::from_millis(250);
        let control = &self.control;
        let goes_on = || !control.is_stopped() && !control.is_finishing();
        while goes_on() {
            let result = sink
                .ready(self.limit)
                .and_then(|()| sink.set_admission(true))
                .and_then(|()| control.gate.resume())
                .and_then(|()| super::wayland::run(self.clone(), skip_initial));
            if !goes_on() {
                break;
            }
            if let Err(error) = control.close(sink, health) {
                self.report(Err(error));
                break;
            }
            if result.is_err() {
                self.report(result);
            }
            skip_initial = true;
            // Worker unparks this thread, including a stop racing with this wait.
            std::thread::park_timeout(backoff);
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    }
}

struct Worker {
    thread: JoinHandle<()>,
    control: Arc<Control>,
    limit: u64,
}

impl Worker {
    fn start(
        sink: Arc<dyn CaptureSink>,
        health: Arc<Health>,
        limit: u64,
        skip_initial: bool,
    ) -> Result<(Self, oneshot::Receiver<Result<(), String>>), String> {
        let (jobs, incoming) = mpsc::sync_channel::<Job>(1);
        let (ready, acknowledged) = oneshot::channel();
        let session = Arc::new(Session::new(limit, jobs, ready));
        let control = session.control.clone();
        let thread = std::thread::Builder::new()
            .name("clip-capture".into())
            .spawn(move || session.run(sink, health, incoming, skip_initial))
            .map_err(|_| "Could not start capture worker")?;
        Ok((
            Self {
                thread,
                control,
                limit,
            },
            acknowledged,
        ))
    }

    fn state(&self) -> Result<bool, String> {
        if self.thread.is_finished() {
            return Err("Capture worker exited".into());
        }
        if self.control.gate.admit().is_none() {
            return Err("Capture is unavailable or transitioning".into());
        }
        self.control
            .status
            .lock()
            .map_err(|_| "Capture state is unavailable")?
            .clone()
    }

    fn close(&self) {
        self.control.stop();
        self.thread.thread().unpark();
    }

    fn let_finish(&self, last: Instant) {
        self.control.let_finish(last);
        self.thread.thread().unpark();
    }

    fn finish(self) -> Result<(), String> {
        self.thread.join().map_err(|_| "Capture worker panicked")?;
        self.control.gate.fence()
    }
}

#[derive(Default)]
struct Runtime {
    worker: Option<Worker>,
    attached: bool,
    terminal_error: Option<String>,
}

impl Runtime {
    /// At once, or after what is under way.
    async fn stop(&mut self, tell: impl FnOnce(&Worker)) -> Result<(), String> {
        if let Some(error) = &self.terminal_error {
            return Err(error.clone());
        }
        if let Some(worker) = self.worker.take() {
            tell(&worker);
            // A cancelled waiter leaves a sticky unverified state, not a false
            // successful pause while the detached fence is still pending.
            self.terminal_error = Some("Capture shutdown is not yet verified".into());
            let result = tokio::time::timeout(
                Duration::from_secs(30),
                tokio::task::spawn_blocking(move || worker.finish()),
            )
            .await
            .map_err(|_| "Capture shutdown timed out".to_owned())
            .and_then(|result| result.map_err(|_| "Capture shutdown task failed".to_owned()))
            .and_then(|result| result);
            self.terminal_error = result.as_ref().err().cloned();
            result?;
        }
        Ok(())
    }
}

/// The end, for whoever does not wait for it.
#[derive(Default)]
struct End {
    cut: bool,
    finishing: Option<Arc<Control>>,
}

pub struct Controller {
    sink: Arc<dyn CaptureSink>,
    health: Arc<Health>,
    runtime: AsyncMutex<Runtime>,
    end: Mutex<End>,
}

impl Controller {
    pub fn new(sink: Arc<dyn CaptureSink>) -> Self {
        Self {
            sink,
            health: Arc::default(),
            runtime: AsyncMutex::new(Runtime::default()),
            end: Mutex::default(),
        }
    }

    fn end(&self) -> MutexGuard<'_, End> {
        self.end.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Resolves with the cause once capture has latched an uncertain storage
    /// outcome. Capture cannot reopen in this process: the owner must exit
    /// non-zero so the service manager restarts it and storage recovery runs.
    pub fn recovery_required(&self) -> impl std::future::Future<Output = String> + Send + 'static {
        let mut recovery = self.health.recovery.subscribe();
        async move {
            let cause = recovery
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|cause| cause.clone());
            match cause {
                Some(cause) => cause,
                // The controller is gone without ever requiring recovery.
                None => std::future::pending().await,
            }
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(worker) = &self.runtime.get_mut().worker {
            worker.close();
        }
    }
}

#[async_trait]
impl CaptureControl for Controller {
    async fn set_paused(&self, paused: bool, max_bytes: u64) -> Result<(), String> {
        let mut runtime = self.runtime.lock().await;
        if let Some(error) = &runtime.terminal_error {
            return Err(error.clone());
        }
        let limit = crate::selection::effective_limit(max_bytes);
        if !paused
            && let Some(worker) = &runtime.worker
            && worker.limit == limit
        {
            return worker.state().map(|_| ());
        }
        runtime.stop(Worker::close).await?;
        if paused {
            runtime.attached = true; // Explicit pause, including private startup: skip bootstrap on resume.
            return Ok(());
        }
        if limit == 0 {
            return Err("Capture byte limit must be positive".into());
        }
        let (worker, ready) = Worker::start(
            self.sink.clone(),
            self.health.clone(),
            limit,
            runtime.attached,
        )?;
        runtime.attached = true;
        runtime.worker = Some(worker);
        tokio::time::timeout(Duration::from_secs(6), ready)
            .await
            .map_err(|_| "Capture startup acknowledgement timed out")?
            .map_err(|_| "Capture worker exited before startup")?
    }

    async fn shutdown(&self, last: Instant) -> Result<(), String> {
        let mut runtime = self.runtime.lock().await;
        let finish = |worker: &Worker| {
            let mut end = self.end();
            if end.cut {
                worker.close();
            } else {
                worker.let_finish(last);
                end.finishing = Some(worker.control.clone());
            }
        };
        let result = runtime.stop(finish).await;
        runtime.terminal_error = Some("Capture owner has shut down".into());
        result
    }

    fn cut(&self) {
        let mut end = self.end();
        end.cut = true;
        if let Some(finishing) = end.finishing.take() {
            finishing.stop();
        } else if let Ok(runtime) = self.runtime.try_lock()
            && let Some(worker) = &runtime.worker
        {
            // The end has not got to it yet.
            worker.close();
        }
    }

    async fn is_paused(&self) -> Result<bool, String> {
        let runtime = self.runtime.lock().await;
        if let Some(error) = &runtime.terminal_error {
            return Err(error.clone());
        }
        match &runtime.worker {
            None => Ok(true),
            Some(worker) => worker.state(),
        }
    }

    fn dropped(&self) -> watch::Receiver<Option<String>> {
        self.health.dropped.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureControl, CaptureSink, Control, Controller, Health, Job, Worker, ingest_jobs,
    };
    use crate::capture::{Admission, IngestError, transfer::Budget};
    use std::{
        collections::VecDeque,
        fs::File,
        io::{Read, Seek, Write},
        sync::{Arc, Mutex, OnceLock, atomic::AtomicBool, mpsc},
        time::{Duration, Instant},
    };

    struct Unavailable;
    impl CaptureSink for Unavailable {
        fn ready(&self, _: u64) -> Result<(), String> {
            Err("injected unavailable engine".into())
        }
        fn ingest(&self, _: &str, _: &File) -> Result<(), IngestError> {
            panic!("admission should stay closed")
        }
    }

    /// Answers each ingest with the next scripted outcome and keeps what it stored.
    #[derive(Default)]
    struct Scripted {
        outcomes: Mutex<VecDeque<Result<(), IngestError>>>,
        stored: Mutex<Vec<Vec<u8>>>,
        calls: Mutex<usize>,
    }
    impl Scripted {
        fn new(outcomes: impl IntoIterator<Item = Result<(), IngestError>>) -> Self {
            Self {
                outcomes: Mutex::new(outcomes.into_iter().collect()),
                ..Self::default()
            }
        }
    }
    impl CaptureSink for Scripted {
        fn ready(&self, _: u64) -> Result<(), String> {
            Ok(())
        }
        fn ingest(&self, _: &str, mut file: &File) -> Result<(), IngestError> {
            *self.calls.lock().unwrap() += 1;
            let outcome = self.outcomes.lock().unwrap().pop_front().unwrap_or(Ok(()));
            if outcome.is_ok() {
                let mut bytes = Vec::new();
                file.rewind().unwrap();
                file.read_to_end(&mut bytes).unwrap();
                self.stored.lock().unwrap().push(bytes);
            }
            outcome
        }
    }

    fn open_control() -> Arc<Control> {
        let control = Arc::new(Control {
            gate: Admission::default(),
            stop: AtomicBool::new(false),
            last: OnceLock::new(),
            status: Mutex::new(Ok(false)),
        });
        control.gate.resume().unwrap();
        control
    }

    fn job(control: &Control, bytes: &[u8]) -> Job {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        Job {
            file,
            mime: "text/plain".into(),
            generation: control.gate.admit().unwrap(),
            _reservation: Arc::new(Budget::default()).reserve(0).unwrap(),
        }
    }

    /// Feed `payloads` through the ingest loop, then disconnect and wait for it.
    fn ingest_all(
        control: &Arc<Control>,
        health: &Arc<Health>,
        sink: &Arc<Scripted>,
        backoff: Duration,
        payloads: &[&[u8]],
    ) {
        let (jobs, incoming) = mpsc::sync_channel(payloads.len());
        for payload in payloads {
            jobs.send(job(control, payload)).unwrap();
        }
        drop(jobs);
        let (control, health, sink) = (control.clone(), health.clone(), sink.clone());
        std::thread::spawn(move || {
            ingest_jobs(&control, &health, sink.as_ref(), &incoming, backoff);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn definite_storage_failure_drops_one_capture_and_keeps_capturing() {
        let control = open_control();
        let health = Arc::new(Health::default());
        let sink = Arc::new(Scripted::new([
            Err(IngestError::Dropped("History queue is full".into())),
            Ok(()),
            Err(IngestError::Dropped("History queue is full".into())),
        ]));
        ingest_all(
            &control,
            &health,
            &sink,
            Duration::ZERO,
            &[b"first", b"second", b"third"],
        );
        assert_eq!(*sink.stored.lock().unwrap(), [b"second".to_vec()]);
        assert!(control.gate.admit().is_some());
        control.gate.fence().unwrap();
        assert!(health.recovery.borrow().is_none());
        let dropped = health.dropped.borrow().clone().unwrap();
        assert!(dropped.contains("History queue is full"), "{dropped}");
        // The next successful capture clears the transient notice.
        ingest_all(&control, &health, &sink, Duration::ZERO, &[b"fourth"]);
        assert_eq!(sink.stored.lock().unwrap().len(), 2);
        assert!(health.dropped.borrow().is_none());
    }

    #[test]
    fn definite_storage_failure_backs_off_instead_of_spinning() {
        let control = open_control();
        let health = Arc::new(Health::default());
        let sink = Arc::new(Scripted::new([Err(IngestError::Dropped(
            "History input byte budget exhausted".into(),
        ))]));
        ingest_all(
            &control,
            &health,
            &sink,
            Duration::from_secs(3600),
            &[b"first", b"second"],
        );
        assert_eq!(*sink.calls.lock().unwrap(), 1);
        assert!(control.gate.admit().is_some());
    }

    /// Nothing comes after the last copy that would be held up by it.
    #[test]
    fn the_last_copy_is_tried_also_right_after_one_that_was_refused() {
        let control = open_control();
        let health = Arc::new(Health::default());
        let refused = || Err(IngestError::Dropped("History queue is full".into()));
        let sink = Arc::new(Scripted::new([refused()]));
        control.let_finish(Instant::now() + Duration::from_secs(60));
        let long = Duration::from_secs(3600);
        ingest_all(&control, &health, &sink, long, &[b"before", b"last"]);
        assert_eq!(*sink.stored.lock().unwrap(), [b"last".to_vec()]);
    }

    #[tokio::test]
    async fn uncertain_storage_failure_latches_and_requires_restart() {
        let controller = Controller::new(Arc::new(Unavailable));
        let recovery = controller.recovery_required();
        let control = open_control();
        let sink = Arc::new(Scripted::new([Err(IngestError::Uncertain(
            "History commit outcome is uncertain; restart required".into(),
        ))]));
        let (jobs, incoming) = mpsc::sync_channel(2);
        jobs.send(job(&control, b"first")).unwrap();
        jobs.send(job(&control, b"second")).unwrap();
        // The loop stops on its own while the sender is still connected.
        let (thread_control, health, thread_sink) =
            (control.clone(), controller.health.clone(), sink.clone());
        std::thread::spawn(move || {
            ingest_jobs(
                &thread_control,
                &health,
                thread_sink.as_ref(),
                &incoming,
                Duration::ZERO,
            );
        })
        .join()
        .unwrap();
        drop(jobs);
        assert_eq!(*sink.calls.lock().unwrap(), 1);
        assert!(sink.stored.lock().unwrap().is_empty());
        assert!(control.gate.admit().is_none());
        assert!(control.gate.fence().is_err());
        assert!(control.gate.resume().is_err());
        let cause = tokio::time::timeout(Duration::from_secs(1), recovery)
            .await
            .expect("uncertain capture must request a restart");
        assert!(cause.contains("uncertain"), "{cause}");
        assert!(controller.dropped().borrow().is_none());
    }

    #[tokio::test]
    async fn unavailable_capture_can_pause_and_shutdown_but_never_restart_after_shutdown() {
        let controller = Controller::new(Arc::new(Unavailable));
        assert!(controller.is_paused().await.unwrap());
        assert!(controller.set_paused(false, 65536).await.is_err());
        assert!(controller.is_paused().await.is_err());
        controller.set_paused(true, 65536).await.unwrap();
        assert!(controller.is_paused().await.unwrap());
        controller.shutdown(Instant::now()).await.unwrap();
        assert!(controller.set_paused(false, 65536).await.is_err());
        assert!(controller.is_paused().await.is_err());
    }

    #[tokio::test]
    async fn uncertain_shutdown_is_latched_across_repeated_privacy_requests() {
        for panics in [false, true] {
            let gate = Admission::default();
            gate.resume().unwrap();
            assert!(
                gate.submit::<()>(gate.admit().unwrap(), || {
                    assert!(!panics, "injected sink panic");
                    Err(IngestError::Uncertain("injected lost reply".into()))
                })
                .is_err()
            );
            assert!(gate.admit().is_none());
            assert!(gate.fence().is_err());
            assert!(gate.resume().is_err());
            let controller = Controller::new(Arc::new(Unavailable));
            controller.runtime.lock().await.worker = Some(Worker {
                thread: std::thread::spawn(|| {}),
                control: Arc::new(Control {
                    gate,
                    stop: AtomicBool::new(false),
                    last: OnceLock::new(),
                    status: Mutex::new(Ok(false)),
                }),
                limit: 65536,
            });
            for paused in [true, true, false] {
                assert!(controller.set_paused(paused, 65536).await.is_err());
                assert!(controller.is_paused().await.is_err());
            }
        }
    }
}
