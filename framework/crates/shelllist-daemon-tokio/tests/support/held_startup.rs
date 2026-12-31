//! Runs a daemon whose start-up waits for its message bus, and stops it there.
//!
//! The daemons' own tests include this file by path. The daemon gets private
//! folders and one private socket for both buses. Nobody answers on that socket
//! until the test lets start-up go on.
use rustix::process::{Pid, Signal, kill_process};
use std::{
    io::{BufRead, BufReader},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
        process::ExitStatusExt,
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// Only reached when something is wrong; a loaded machine must not get there.
const DEADLINE: Duration = Duration::from_secs(60);

struct Process(Child);
impl Process {
    fn exit(&mut self) -> Option<ExitStatus> {
        let started = Instant::now();
        while started.elapsed() < DEADLINE {
            if let Some(status) = self.0.try_wait().unwrap() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Held {
    daemon: Process,
    listener: UnixListener,
    first: UnixStream,
    root: tempfile::TempDir,
}

/// Returns when the daemon has asked for its bus, which is still silent.
fn start(binary: &str, configure: impl Fn(&mut Command, &Path)) -> Held {
    let root = tempfile::Builder::new()
        .prefix("held-")
        .tempdir_in("/tmp")
        .unwrap();
    let path = |name: &str| root.path().join(name);
    std::fs::create_dir(path("run")).unwrap();
    std::fs::set_permissions(path("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(path("held")).unwrap();
    let address = format!("unix:path={}", path("held").display());
    let mut command = Command::new(binary);
    command
        .arg("daemon")
        .env_clear()
        .env("HOME", root.path())
        .env("XDG_RUNTIME_DIR", path("run"))
        .env("XDG_STATE_HOME", path("state"))
        .env("XDG_CONFIG_HOME", path("config"))
        .env("XDG_DATA_HOME", path("data"))
        .env("XDG_CACHE_HOME", path("cache"))
        .env("DBUS_SESSION_BUS_ADDRESS", &address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(path("log")).unwrap());
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    configure(&mut command, root.path());
    let mut daemon = Process(command.spawn().unwrap());
    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let first = loop {
        if let Ok((stream, _)) = listener.accept() {
            break stream;
        }
        let log = || std::fs::read_to_string(path("log")).unwrap_or_default();
        assert!(
            daemon.0.try_wait().unwrap().is_none(),
            "{binary}: {}",
            log()
        );
        assert!(started.elapsed() < DEADLINE, "{binary}: {}", log());
        std::thread::sleep(Duration::from_millis(5));
    };
    listener.set_nonblocking(false).unwrap();
    first.set_nonblocking(false).unwrap();
    Held {
        daemon,
        listener,
        first,
        root,
    }
}

impl Held {
    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.daemon.0), signal).unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.path().join("log")).unwrap()
    }

    /// Lets start-up go on, with a private bus behind the socket.
    fn release(&self) -> Process {
        let config = self.root.path().join("bus.conf");
        std::fs::write(&config, include_str!("../session.conf")).unwrap();
        let bus = self.root.path().join("bus");
        let mut process = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .arg(format!("--address=unix:path={}", bus.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is required for this test");
        let mut ready = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let first = self.first.try_clone().unwrap();
        let listener = self.listener.try_clone().unwrap();
        // Ends with the test process; `accept` has no other way to stop.
        std::thread::spawn(move || {
            let streams = std::iter::once(Ok(first)).chain(listener.incoming());
            for client in streams.map_while(Result::ok) {
                let Ok(server) = UnixStream::connect(&bus) else {
                    return;
                };
                join(&client, &server);
                join(&server, &client);
            }
        });
        Process(process)
    }
}

fn join(from: &UnixStream, to: &UnixStream) {
    let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(std::net::Shutdown::Write);
    });
}

/// Start-up completes after the signal, says so with `started`, and the daemon
/// then ends through its usual clean-up.
pub fn a_signal_is_kept_until_startup_is_done(
    binary: &str,
    started: &str,
    configure: impl Fn(&mut Command, &Path),
) {
    for signal in [Signal::TERM, Signal::INT] {
        let mut held = start(binary, &configure);
        held.signal(signal);
        let _bus = held.release();
        let status = held.daemon.exit();
        let log = held.log();
        assert!(
            status.is_some_and(|status| status.success()),
            "{binary}, {signal:?}: {status:?}\n{log}"
        );
        assert!(log.contains(started), "{binary}, {signal:?}: {log}");
    }
}

/// Start-up never completes. Without a signal the daemon keeps waiting; after
/// one it ends by itself, with an error.
pub fn a_signal_ends_a_stuck_startup(binary: &str, configure: impl Fn(&mut Command, &Path)) {
    let mut held = start(binary, configure);
    held.signal(Signal::TERM);
    let status = held.daemon.exit();
    assert_eq!(
        status.map(|status| (status.code(), status.signal())),
        Some((Some(1), None)),
        "{binary}: {}",
        held.log()
    );
}
