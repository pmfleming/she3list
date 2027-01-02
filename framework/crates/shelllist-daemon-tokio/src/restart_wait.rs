//! Tells systemd that the daemon has run well, so that its next failure counts as the first.
//!
//! After each failure systemd waits longer before it starts a service again, and no healthy
//! run sets that back by itself: a daemon that failed in the morning would still wait the
//! longest time in the evening. [`Shutdown::wait`](crate::Shutdown::wait) does it for every
//! daemon. The unit needs `NotifyAccess=main`, without which there is no notify socket, and
//! systemd 258. An older one ignores the message.
use crate::serving;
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

/// For how long a daemon has to answer on its socket.
pub(crate) const WELL: Duration = Duration::from_secs(60);

/// Waits for `end`. Once the daemon has answered on its socket for `well`, and not before,
/// systemd is told on `socket`, one time.
///
/// Nothing runs beside this: who stops waiting, or is at the end, sends nothing any more.
pub(crate) async fn reset_once_well(
    end: impl Future<Output = ()>,
    well: Duration,
    socket: Option<&OsStr>,
) {
    let mut end = pin!(end);
    if let Some(socket) = socket {
        let reset = async {
            serving::without_a_break(well).await;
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

/// The two forms that systemd gives. A path that does not begin at the root would be looked for
/// wherever the daemon was started, and an address without a name is nobody.
fn address(socket: &OsStr) -> io::Result<SocketAddr> {
    match socket.as_bytes() {
        [b'@', name @ ..] if !name.is_empty() => SocketAddr::from_abstract_name(name),
        [b'/', ..] => SocketAddr::from_pathname(socket),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NOTIFY_SOCKET is neither an absolute path nor an abstract name",
        )),
    }
}

/// One datagram. Waits while the queue of systemd is full.
async fn tell(socket: &OsStr) -> io::Result<()> {
    let address = address(socket)?;
    let sender = UnixDatagram::unbound()?;
    sender.connect_addr(&address)?;
    sender.set_nonblocking(true)?;
    let sender = tokio::net::UnixDatagram::from_std(sender)?;
    sender.send(b"RESTART_RESET=1").await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::{address, reset_once_well};
    use crate::{
        Shutdown, abandoned::capture::Logs, notify_socket, serving::Serving,
        socket::tests::Directory,
    };
    use rustix::process::{Pid, Signal, kill_process};
    use std::{
        ffi::OsStr,
        io::{BufRead as _, BufReader, Lines},
        os::{
            linux::net::SocketAddrExt as _,
            unix::net::{SocketAddr, UnixDatagram},
        },
        path::Path,
        process::{Child, ChildStdout, Command, Stdio},
        time::{Duration, Instant},
    };

    const WELL: &str = "RESTART_WAIT_TEST_MILLISECONDS";
    const KIND: &str = "RESTART_WAIT_TEST_KIND";
    const SHORT: Duration = Duration::from_millis(300);
    /// Nothing takes this long, also on a busy machine.
    const LONG: Duration = Duration::from_secs(30);

    /// A daemon in a process of its own, for its environment and its signals.
    struct Daemon(Child, Lines<BufReader<ChildStdout>>);
    impl Daemon {
        fn start(well: Duration, socket: Option<&str>) -> Self {
            Self::of_kind("usual", well, socket, Path::new("/"))
        }
        fn of_kind(kind: &str, well: Duration, socket: Option<&str>, folder: &Path) -> Self {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", "restart_wait::tests::daemon_process"])
                .arg("--nocapture")
                .env(WELL, well.as_millis().to_string())
                .env(KIND, kind)
                .env_remove("NOTIFY_SOCKET")
                .current_dir(folder)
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

    /// Does nothing in an ordinary run; `Daemon` starts it with the variables set.
    #[test]
    fn daemon_process() {
        let Ok(well) = std::env::var(WELL) else {
            return;
        };
        let well = Duration::from_millis(well.parse().unwrap());
        let kind = std::env::var(KIND).unwrap();
        // As `take_notify_socket` does in `main`, where `tests/notify_socket.rs` tries it. Here
        // are threads already.
        notify_socket::keep(std::env::var_os("NOTIFY_SOCKET"));
        serve(&kind, well);
    }

    #[tokio::main(flavor = "current_thread")]
    async fn serve(kind: &str, well: Duration) {
        let mut shutdown = Shutdown::register().unwrap();
        shutdown.well = well;
        println!("ready");
        // It waits for its end from its first moment, whenever it begins to serve.
        let serving = async {
            match kind {
                "never" => std::future::pending().await,
                "late" => tokio::time::sleep(well * 3).await,
                _ => {}
            }
            let _serving = Serving::begin();
            std::future::pending().await
        };
        tokio::select! {
            () = shutdown.wait() => {}
            () = serving => {}
        }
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
    fn the_time_runs_from_when_the_daemon_serves_and_not_from_when_it_waits() {
        let directory = Directory::new();
        let path = directory.0.join("notify");
        let socket = UnixDatagram::bind(&path).unwrap();
        let started = Instant::now();
        let _late = Daemon::of_kind("late", SHORT, path.to_str(), Path::new("/"));
        assert_eq!(heard(&socket, LONG).unwrap(), b"RESTART_RESET=1");
        assert!(started.elapsed() >= SHORT * 4, "{:?}", started.elapsed());
        let mut never = Daemon::of_kind("never", SHORT, path.to_str(), Path::new("/"));
        assert_eq!(heard(&socket, SHORT * 4), None, "it never served");
        never.ends_at_once();
    }

    #[test]
    fn only_an_absolute_path_and_a_name_are_an_address() {
        for good in ["/run/user/1000/systemd/notify", "@name"] {
            assert!(address(OsStr::new(good)).is_ok(), "{good}");
        }
        for bad in ["", "@", "notify", "./notify", "vsock:2:1234"] {
            assert!(address(OsStr::new(bad)).is_err(), "{bad}");
        }
        // Somebody listens there, in the folder in which the daemon runs.
        let directory = Directory::new();
        let socket = UnixDatagram::bind(directory.0.join("notify")).unwrap();
        let mut daemon = Daemon::of_kind("usual", SHORT, Some("notify"), &directory.0);
        assert_eq!(heard(&socket, SHORT * 3), None);
        daemon.ends_at_once();
    }

    #[tokio::test]
    async fn the_journal_has_it_when_systemd_could_not_be_told() {
        let (logs, _capture) = Logs::start();
        let _serving = Serving::begin();
        let warned = async {
            while logs
                .matching(&["WARN", "healthy run", "neither"])
                .is_empty()
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waiting = reset_once_well(warned, Duration::ZERO, Some(OsStr::new("@")));
        tokio::time::timeout(LONG, waiting).await.unwrap();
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
