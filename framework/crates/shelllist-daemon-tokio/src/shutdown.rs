use std::time::Duration;

use crate::restart_wait;
use anyhow::{Context, Result};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::oneshot,
};

/// How long start-up may go on after a stop signal. Shorter than the stop limit
/// of every service unit, so that a stuck daemon ends by itself.
const STARTUP_LIMIT: Duration = Duration::from_secs(10);

/// The stop signals of a daemon, SIGTERM and SIGINT, caught from the moment this
/// is created.
///
/// Create it before anything else a daemon does. A signal during start-up is then
/// kept until [`Shutdown::wait`], and the daemon ends with its usual clean-up
/// instead of being killed. If start-up does not get that far in ten seconds, the
/// process exits with an error: a stuck start-up can hold a blocking thread that
/// nothing can stop.
#[must_use = "a stop signal ends the process without clean-up unless it is awaited"]
pub struct Shutdown {
    requested: oneshot::Receiver<()>,
    started: oneshot::Sender<()>,
    pub(crate) well: Duration,
}

impl Shutdown {
    /// Must be called inside a Tokio runtime. The limit holds even while the
    /// calling task blocks its thread, provided the runtime has other threads.
    pub fn register() -> Result<Self> {
        Self::with_startup_limit(STARTUP_LIMIT)
    }

    fn with_startup_limit(limit: Duration) -> Result<Self> {
        let mut terminate = signal(SignalKind::terminate()).context("listen for SIGTERM")?;
        let mut interrupt = signal(SignalKind::interrupt()).context("listen for SIGINT")?;
        let (request, requested) = oneshot::channel();
        let (started, startup) = oneshot::channel::<()>();
        tokio::spawn(async move {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
            let _ = request.send(());
            // Also ends when start-up failed and dropped its half.
            if tokio::time::timeout(limit, startup).await.is_err() {
                tracing::error!(
                    ?limit,
                    "start-up did not finish after a stop signal; exiting"
                );
                std::process::exit(1);
            }
        });
        Ok(Self {
            requested,
            started,
            well: restart_wait::WELL,
        })
    }

    /// Start-up is complete: return at the first stop signal, or at once if one
    /// has arrived already.
    ///
    /// A daemon that waits here for a minute has run well. systemd is told then that the next
    /// failure counts as the first, if the unit has `NotifyAccess=main`.
    pub async fn wait(self) {
        let _ = self.started.send(());
        let stop = async { drop(self.requested.await) };
        let socket = std::env::var_os("NOTIFY_SOCKET");
        restart_wait::reset_once_well(stop, self.well, socket.as_deref()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::process::{Pid, Signal, kill_process};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::process::ExitStatusExt,
        process::{Child, ChildStdin, ChildStdout, Command, Stdio},
        time::Instant,
    };

    const CHILD: &str = "SHUTDOWN_TEST_CHILD";

    /// Signals reach a whole process, so each case runs in one of its own.
    struct Daemon {
        process: Child,
        // Apart from `process`, whose `wait` would close it.
        input: ChildStdin,
        output: BufReader<ChildStdout>,
    }
    impl Daemon {
        fn start(case: &str) -> Self {
            let mut process = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "shutdown::tests::daemon_process", "--nocapture"])
                .env(CHILD, case)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut daemon = Self {
                input: process.stdin.take().unwrap(),
                output: BufReader::new(process.stdout.take().unwrap()),
                process,
            };
            assert!(daemon.prints("starting"));
            daemon
        }
        fn prints(&mut self, expected: &str) -> bool {
            self.output
                .by_ref()
                .lines()
                .map_while(Result::ok)
                .any(|line| line.ends_with(expected))
        }
        fn signal(&self, signal: Signal) {
            kill_process(Pid::from_child(&self.process), signal).unwrap();
        }
        fn finish_startup(&mut self) {
            let _ = writeln!(self.input);
        }
    }
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    /// Does nothing in an ordinary run; `Daemon` starts it with the variable set.
    #[tokio::test]
    async fn daemon_process() {
        let Ok(case) = std::env::var(CHILD) else {
            return;
        };
        let limit = match case.as_str() {
            "stuck" => Duration::from_millis(300),
            _ => Duration::from_secs(60),
        };
        let shutdown = Shutdown::with_startup_limit(limit).unwrap();
        println!("starting");
        // Start-up work that only ends when the test says so.
        tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
            .await
            .unwrap()
            .unwrap();
        if case == "failed" {
            drop(shutdown);
            tokio::time::sleep(Duration::from_millis(100)).await;
            println!("start-up failed");
            return;
        }
        println!("started");
        shutdown.wait().await;
        println!("cleaned up");
    }

    #[test]
    fn a_signal_during_startup_is_kept_for_the_usual_clean_up() {
        for signal in [Signal::TERM, Signal::INT] {
            let mut daemon = Daemon::start("held");
            daemon.signal(signal);
            daemon.finish_startup();
            assert!(daemon.prints("cleaned up"), "{signal:?}");
            assert!(daemon.process.wait().unwrap().success(), "{signal:?}");
        }
    }

    #[test]
    fn a_signal_after_startup_ends_the_wait() {
        let mut daemon = Daemon::start("held");
        daemon.finish_startup();
        assert!(daemon.prints("started"));
        daemon.signal(Signal::TERM);
        assert!(daemon.prints("cleaned up"));
        assert!(daemon.process.wait().unwrap().success());
    }

    #[test]
    fn a_stuck_startup_ends_soon_after_a_signal_and_never_without_one() {
        let mut daemon = Daemon::start("stuck");
        std::thread::sleep(Duration::from_millis(600));
        assert!(daemon.process.try_wait().unwrap().is_none());
        let signalled = Instant::now();
        daemon.signal(Signal::TERM);
        // Its input stays open, so the blocking thread never ends.
        let status = daemon.process.wait().unwrap();
        assert_eq!((status.code(), status.signal()), (Some(1), None));
        assert!(signalled.elapsed() >= Duration::from_millis(300));
    }

    #[test]
    fn a_failed_startup_reports_its_own_error() {
        let mut daemon = Daemon::start("failed");
        daemon.signal(Signal::TERM);
        daemon.finish_startup();
        assert!(daemon.prints("start-up failed"));
        assert!(daemon.process.wait().unwrap().success());
    }
}
