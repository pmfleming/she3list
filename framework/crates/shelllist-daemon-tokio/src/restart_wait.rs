//! Tells systemd that the daemon has run well, so that its next failure counts as the first.
//!
//! After each failure systemd waits longer before it starts a service again, and no healthy
//! run sets that back by itself: a daemon that failed in the morning would still wait the
//! longest time in the evening. [`Shutdown::wait`](crate::Shutdown::wait) does it for every
//! daemon. The unit needs `NotifyAccess=main`, without which there is no notify socket, and
//! systemd 258. An older one ignores the message.
//!
//! Programs that the daemon starts inherit `NOTIFY_SOCKET`. Take it out of the environment of
//! those that are not its own, such as the applications of the person.
use std::{
    ffi::OsStr,
    io,
    os::{
        linux::net::SocketAddrExt as _,
        unix::{
            ffi::OsStrExt as _,
            net::{SocketAddr, UnixDatagram},
        },
    },
    pin::pin,
    time::Duration,
};

/// For how long a daemon has to run without ending.
pub(crate) const WELL: Duration = Duration::from_secs(60);

/// Waits for `end`. If that takes longer than `well`, systemd is told once on `socket`.
///
/// Nothing runs beside this: who stops waiting, or is at the end, sends nothing any more.
pub(crate) async fn reset_once_well(
    end: impl Future<Output = ()>,
    well: Duration,
    socket: Option<&OsStr>,
) {
    let mut end = pin!(end);
    if let Some(socket) = socket.filter(|socket| !socket.is_empty()) {
        let reset = async {
            tokio::time::sleep(well).await;
            tell(socket).await
        };
        tokio::select! {
            biased;
            () = &mut end => return,
            told = reset => match told {
                Ok(()) => tracing::debug!("systemd begins again with the shortest wait"),
                Err(error) => tracing::warn!(%error, "could not tell systemd of the healthy run"),
            },
        }
    }
    end.await;
}

/// One datagram. Waits while the queue of systemd is full.
async fn tell(socket: &OsStr) -> io::Result<()> {
    let address = match socket.as_bytes() {
        [b'@', name @ ..] => SocketAddr::from_abstract_name(name)?,
        path => SocketAddr::from_pathname(OsStr::from_bytes(path))?,
    };
    let sender = UnixDatagram::unbound()?;
    sender.connect_addr(&address)?;
    sender.set_nonblocking(true)?;
    let sender = tokio::net::UnixDatagram::from_std(sender)?;
    sender.send(b"RESTART_RESET=1").await.map(drop)
}

#[cfg(test)]
mod tests {
    use crate::{Shutdown, socket::tests::Directory};
    use rustix::process::{Pid, Signal, kill_process};
    use std::{
        io::{BufRead as _, BufReader, Lines},
        os::{
            linux::net::SocketAddrExt as _,
            unix::net::{SocketAddr, UnixDatagram},
        },
        process::{Child, ChildStdout, Command, Stdio},
        time::{Duration, Instant},
    };

    const CHILD: &str = "RESTART_WAIT_TEST_MILLISECONDS";
    const SHORT: Duration = Duration::from_millis(300);
    /// Nothing takes this long, also on a busy machine.
    const LONG: Duration = Duration::from_secs(30);

    /// A daemon in a process of its own, for its environment and its signals.
    struct Daemon(Child, Lines<BufReader<ChildStdout>>);
    impl Daemon {
        fn start(well: Duration, socket: Option<&str>) -> Self {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", "restart_wait::tests::daemon_process"])
                .arg("--nocapture")
                .env(CHILD, well.as_millis().to_string())
                .env_remove("NOTIFY_SOCKET")
                .stdout(Stdio::piped());
            if let Some(socket) = socket {
                command.env("NOTIFY_SOCKET", socket);
            }
            let mut child = command.spawn().unwrap();
            let lines = BufReader::new(child.stdout.take().unwrap()).lines();
            // Kept open: the process writes to it until its end.
            let mut daemon = Self(child, lines);
            let mut lines = daemon.1.by_ref().map_while(Result::ok);
            assert!(lines.any(|line| line.ends_with("ready")));
            daemon
        }
        fn ends_at_once(&mut self) {
            assert!(self.0.try_wait().unwrap().is_none(), "it runs no more");
            let asked = Instant::now();
            kill_process(Pid::from_child(&self.0), Signal::TERM).unwrap();
            assert!(self.0.wait().unwrap().success());
            assert!(asked.elapsed() < LONG, "{:?}", asked.elapsed());
        }
    }
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Does nothing in an ordinary run; `Daemon` starts it with the variable set.
    #[tokio::test]
    async fn daemon_process() {
        let Ok(well) = std::env::var(CHILD) else {
            return;
        };
        let mut shutdown = Shutdown::register().unwrap();
        shutdown.well = Duration::from_millis(well.parse().unwrap());
        println!("ready");
        shutdown.wait().await;
    }

    fn heard(socket: &UnixDatagram, within: Duration) -> Option<Vec<u8>> {
        socket.set_read_timeout(Some(within)).unwrap();
        let mut message = [0; 64];
        let length = socket.recv(&mut message).ok()?;
        Some(message[..length].to_vec())
    }

    #[test]
    fn systemd_is_told_once_after_the_healthy_time() {
        let directory = Directory::new();
        let path = directory.0.join("notify");
        let socket = UnixDatagram::bind(&path).unwrap();
        let started = Instant::now();
        let mut daemon = Daemon::start(SHORT, path.to_str());
        assert_eq!(heard(&socket, LONG).unwrap(), b"RESTART_RESET=1");
        assert!(started.elapsed() >= SHORT);
        assert_eq!(heard(&socket, SHORT * 3), None, "told a second time");
        daemon.ends_at_once();
        assert_eq!(heard(&socket, SHORT), None, "told at the end");
    }

    #[test]
    fn the_socket_may_have_an_abstract_name() {
        let name = format!("shelllist-restart-wait-{}", std::process::id());
        let address = SocketAddr::from_abstract_name(&name).unwrap();
        let socket = UnixDatagram::bind_addr(&address).unwrap();
        let _daemon = Daemon::start(SHORT, Some(&format!("@{name}")));
        assert_eq!(heard(&socket, LONG).unwrap(), b"RESTART_RESET=1");
    }

    #[test]
    fn a_daemon_that_ends_before_tells_nothing_and_does_not_wait_for_the_time() {
        let directory = Directory::new();
        let path = directory.0.join("notify");
        let socket = UnixDatagram::bind(&path).unwrap();
        Daemon::start(LONG * 2, path.to_str()).ends_at_once();
        assert_eq!(heard(&socket, SHORT), None);
    }

    #[test]
    fn without_a_socket_or_with_one_that_is_gone_the_daemon_runs_on() {
        let directory = Directory::new();
        let path = directory.0.join("notify");
        // Somebody listens, but the daemon was not told of it.
        let socket = UnixDatagram::bind(&path).unwrap();
        let gone = directory.0.join("gone");
        for given in [None, Some(""), gone.to_str()] {
            let mut daemon = Daemon::start(SHORT, given);
            assert_eq!(heard(&socket, SHORT * 3), None, "{given:?}");
            daemon.ends_at_once();
        }
    }

    #[test]
    fn a_systemd_that_does_not_read_does_not_hold_up_the_end() {
        let directory = Directory::new();
        let path = directory.0.join("notify");
        let socket = UnixDatagram::bind(&path).unwrap();
        // Each from a socket of its own, whose buffer would be full before the queue is.
        let send = || {
            let sender = UnixDatagram::unbound().unwrap();
            sender.set_nonblocking(true).unwrap();
            sender.send_to(b"full", &path)
        };
        let full = std::iter::repeat_with(send).take_while(Result::is_ok);
        let full = full.count();
        let mut daemon = Daemon::start(SHORT, path.to_str());
        std::thread::sleep(SHORT * 3);
        daemon.ends_at_once();
        for _ in 0..full {
            assert_eq!(heard(&socket, SHORT).unwrap(), b"full");
        }
        assert_eq!(heard(&socket, SHORT), None, "told after the end had begun");
    }
}
