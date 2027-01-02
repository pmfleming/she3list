//! The whole daemon, on threads of its own.
use std::{
    any::Any,
    pin::Pin,
    sync::{Arc, Weak},
    time::Duration,
};

use anyhow::{Context, Result};
use shelllist_daemon_core::api::Daemon as _;
use shelllist_daemon_tokio::frames::FrameListener;
use tokio::{
    runtime::{Builder, Runtime},
    sync::oneshot,
    time::Instant,
};

use super::{BluetoothDaemon, serve};
use crate::{
    Config,
    bluez::RecoveringBackend,
    pairing::PairingBroker,
    task::{Stopping, within},
};

/// How long a stop may take. The daemon gets the first part. The rest is for work that
/// nobody can break off: files, and what PipeWire was asked. The longest wait for an answer
/// of PipeWire is of eight seconds.
#[derive(Clone, Copy)]
struct Limits {
    daemon: Duration,
    all: Duration,
}

/// `TimeoutStopSec` of the unit is longer.
const LIMITS: Limits = Limits {
    daemon: Duration::from_secs(20),
    all: Duration::from_secs(30),
};
/// How long the tasks may take that were told to end.
const TASKS_LIMIT: Duration = Duration::from_secs(1);
/// `bluer` never ends two idle tasks of a session with BlueZ, nor closes its connection. If
/// the session was given up while it began, there may be fewer.
const LEFT_BY_BLUER: usize = 2;

/// The whole daemon, from its files to its socket, until `stop` ends.
///
/// `stop` also ends a start that still waits for the bus or for obexd. The daemon runs on
/// threads of its own, and they end with it: when this returns, no task, thread, socket or
/// bus connection of the daemon is left.
///
/// This returns within 30 seconds of the stop, and usually at once. From the stop on nobody
/// is answered any more. Each thing that the daemon has to end gets a few seconds, 20 in all;
/// what BlueZ or obexd has not answered by then is broken off, as when a process ends. The
/// remaining time is for a question to PipeWire and for the disk. What did not end in time is
/// in the log. Only a thread that hangs in such work can be left then, until the process ends.
/// If the system has no thread to give for the last wait, this does not wait for the threads:
/// they are told to end, and that is in the log.
///
/// Whoever drops this instead of waiting for it ends the daemon as well, but without the usual
/// clean-up.
///
/// The runtime that this is called on needs its clock (`enable_time`), and has to get to this
/// task: who blocks it makes the stop longer. Its threads for blocking work are not needed.
///
/// # Errors
/// Why the daemon did not start, or could not go on: the connection to the session bus is
/// lost, for instance. It has ended then as after a stop.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    bounded(LIMITS, |stop| whole(config, stop), stop).await
}

/// The stop as the daemon sees it. It drops this as soon as it begins to end, for whatever
/// reason: from then on the time runs.
pub(super) type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

async fn bounded<D>(
    limits: Limits,
    daemon: impl FnOnce(Stop) -> D,
    stop: impl Future<Output = ()>,
) -> Result<()>
where
    D: Future<Output = (Result<()>, Left)> + Send + 'static,
{
    let threads = Threads::start()?;
    let (ask, asked) = oneshot::channel::<()>();
    let (works, ends) = oneshot::channel::<()>();
    let mut daemon = threads.runtime().spawn(daemon(Box::pin(async move {
        let _works = works;
        let _ = asked.await;
    })));
    tokio::select! {
        () = stop => drop(ask),
        _ = ends => {}
    }
    let limit = Instant::now() + limits.all;
    let ended = within(limits.daemon, "the daemon", &mut daemon).await;
    daemon.abort();
    let (ended, left) = match ended {
        Some(Ok((result, left))) => (Some(Ok(result)), left),
        Some(Err(error)) => (Some(Err(error)), Left::default()),
        None => (None, Left::default()),
    };
    threads.end(&left, limit).await;
    for (what, held) in &left.objects {
        if held.strong_count() > 0 {
            tracing::warn!("something has outlived the stop of bt-daemon: {what}");
        }
    }
    let ended = ended.context("bt-daemon was broken off before it had ended")?;
    ended.context("bt-daemon broke down")?
}

/// What to look for when the daemon has ended: there is nothing of it then.
#[derive(Default)]
pub(super) struct Left {
    /// Sessions with BlueZ that were there, and those that were given up while they began.
    opened: usize,
    given_up: usize,
    /// Everything else of the daemon hangs on these.
    objects: Vec<(&'static str, Weak<dyn Any + Send + Sync>)>,
}

impl Left {
    pub(super) fn watch<T: Send + Sync + 'static>(&mut self, what: &'static str, it: &Arc<T>) {
        let it: Weak<T> = Arc::downgrade(it);
        self.objects.push((what, it));
    }
}

async fn whole(config: Config, stop: Stop) -> (Result<()>, Left) {
    let mut left = Left::default();
    // First of all: a second daemon ends here, before it has touched anything.
    let listener = match listen(&config).await {
        Ok(listener) => listener,
        Err(error) => return (Err(error), left),
    };
    let backend = match RecoveringBackend::load(&config) {
        Ok(backend) => backend,
        Err(error) => return (Err(error), left),
    };
    let pairing = PairingBroker::new(backend.identity_registry());
    left.watch("the backend", &backend);
    left.watch("the pairing broker", &pairing);
    left.watch("the known devices", &backend.identity_registry());
    let stopping = Stopping::default();
    backend.start_recovery(pairing.clone(), stopping.clone());
    let daemon = BluetoothDaemon::new(
        backend.clone(),
        pairing.clone(),
        backend.keyring(),
        &config,
        stopping.clone(),
    );
    let served = serve(listener, Arc::new(daemon), stop, &mut left);
    let result = served.await;
    // It may have ended before anybody could ask for anything.
    stopping.begin();
    let saved = backend.shutdown(&pairing).await;
    (left.opened, left.given_up) = backend.sessions();
    for generation in backend.generations() {
        left.objects.push(("a session with BlueZ", generation));
    }
    (result.and(saved), left)
}

async fn listen(config: &Config) -> Result<FrameListener> {
    let runtime_dir = config.runtime_dir.as_deref();
    let runtime_dir =
        runtime_dir.context("XDG_RUNTIME_DIR is required for the Bluetooth socket")?;
    FrameListener::bind(runtime_dir, bt_api::BtDaemon::SOCKET).await
}

struct Threads(Option<Runtime>);

impl Threads {
    fn start() -> Result<Self> {
        let runtime = Builder::new_multi_thread()
            .thread_name("bt-daemon")
            .enable_all()
            .build()
            .context("start the threads of bt-daemon")?;
        Ok(Self(Some(runtime)))
    }

    fn runtime(&self) -> &Runtime {
        self.0
            .as_ref()
            .expect("the threads run until they are ended")
    }

    /// Waits until no more tasks are left than `bluer` keeps, and then ends every
    /// thread, until `limit`.
    async fn end(mut self, daemon: &Left, limit: Instant) {
        let expected = daemon.opened * LEFT_BY_BLUER;
        let most = expected + daemon.given_up * LEFT_BY_BLUER;
        let metrics = self.runtime().metrics();
        let settled = Instant::now() + TASKS_LIMIT;
        while metrics.num_alive_tasks() > most && Instant::now() < settled {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let left = metrics.num_alive_tasks();
        if left > most {
            tracing::warn!(left, most, "tasks have outlived the stop of bt-daemon");
        } else if left != expected {
            // Of a session that was given up. In a test that has none, `bluer` is another
            // one, and could hide a task of the daemon.
            tracing::debug!(left, expected, "not the tasks that bluer keeps");
        }
        if !self.end_threads(limit).await {
            tracing::warn!("blocking work has outlived the stop of bt-daemon");
        }
    }

    /// Returns whether they have ended. This needs a thread of its own: those of the caller
    /// may be busy for as long as they like.
    async fn end_threads(&mut self, limit: Instant) -> bool {
        let (give, given) = std::sync::mpsc::channel::<Runtime>();
        let (done, ended) = oneshot::channel();
        let last = std::thread::Builder::new()
            .name("bt-daemon-end".into())
            .spawn(move || {
                let Ok(runtime) = given.recv() else { return };
                runtime.shutdown_timeout(limit.saturating_duration_since(Instant::now()));
                let _ = done.send(Instant::now() < limit);
            });
        let last = match last {
            Ok(last) => last,
            Err(error) => {
                // The runtime stays here, and the others are told to end when this is
                // dropped. They must not be waited for on a thread of the caller.
                tracing::warn!(%error, "no thread to wait for the end of the others");
                return false;
            }
        };
        let Some(runtime) = self.0.take() else {
            return false;
        };
        let _ = give.send(runtime);
        let ended = tokio::time::timeout_at(limit, ended).await;
        let ended = matches!(ended, Ok(Ok(true)));
        if ended {
            // It has nothing left to do.
            let _ = last.join();
        }
        ended
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        // Here nobody can wait.
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daemon hangs, and so does a thread of it. The stop still has an end.
    #[tokio::test]
    async fn a_stop_ends_whatever_the_daemon_does() {
        let limits = Limits {
            daemon: Duration::from_millis(50),
            all: Duration::from_millis(200),
        };
        let (release, released) = std::sync::mpsc::channel::<()>();
        let daemon = |stop: Stop| async move {
            tokio::task::spawn_blocking(move || released.recv());
            stop.await;
            std::future::pending().await
        };
        let ended = bounded(limits, daemon, std::future::ready(())).await;
        let error = ended.unwrap_err().to_string();
        assert_eq!(error, "bt-daemon was broken off before it had ended");
        // The thread was still there.
        release.send(()).unwrap();
    }

    /// The caller has one thread for blocking work, and that is busy.
    #[test]
    fn a_stop_does_not_need_the_threads_of_the_caller() {
        let caller = Builder::new_current_thread()
            .enable_time()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let (release, released) = std::sync::mpsc::channel::<()>();
        caller.spawn_blocking(move || released.recv());
        let daemon = |stop: Stop| async move {
            stop.await;
            (Ok(()), Left::default())
        };
        let ended = bounded(LIMITS, daemon, std::future::ready(()));
        let ended =
            caller.block_on(async { tokio::time::timeout(Duration::from_secs(5), ended).await });
        // First: otherwise the test would hang here instead of failing.
        release.send(()).unwrap();
        ended.expect("the stop waits for the caller").unwrap();
    }

    /// The daemon may have no more threads when it stops. This needs a process of its own,
    /// because the limit is for all threads of one.
    #[test]
    fn a_stop_without_another_thread_ends() {
        const NAME: &str = "daemon::run::tests::a_stop_without_another_thread_ends";
        const INSIDE: &str = "BT_DAEMON_TEST_NO_THREADS";
        if std::env::var_os(INSIDE).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env(INSIDE, "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && text.contains("1 passed"),
                "{text}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let (held, left) = oneshot::channel::<()>();
        let daemon = |stop: Stop| async move {
            tokio::spawn(async move {
                let _held = held;
                std::future::pending::<()>().await
            });
            stop.await;
            (Ok(()), Left::default())
        };
        let stop = async {
            use rustix::process::{Resource, Rlimit, setrlimit};
            let none = Rlimit {
                current: Some(0),
                maximum: Some(0),
            };
            setrlimit(Resource::Nproc, none).unwrap();
            let one = std::thread::Builder::new().spawn(|| ());
            assert!(one.is_err(), "the limit does not hold for this user");
        };
        let caller = Builder::new_current_thread().enable_time().build().unwrap();
        caller.block_on(async {
            bounded(LIMITS, daemon, stop).await.unwrap();
            // The threads were told to end, with what was left on them.
            let gone = tokio::time::timeout(Duration::from_secs(5), left).await;
            assert!(gone.expect("the threads go on").is_err());
        });
    }

    /// The time runs from the moment at which the daemon begins to end, also by itself.
    #[tokio::test]
    async fn a_daemon_that_ends_by_itself_has_no_more_time() {
        let limits = Limits {
            daemon: Duration::from_millis(50),
            all: Duration::from_millis(200),
        };
        let daemon = |stop: Stop| async move {
            drop(stop);
            std::future::pending().await
        };
        let ended = bounded(limits, daemon, std::future::pending()).await;
        assert!(ended.is_err());
    }
}
