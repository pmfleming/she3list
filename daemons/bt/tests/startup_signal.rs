//! Signals that come before the daemon has started, and while it stops, and a start that
//! fails. It is alone with a private bus, or with a socket where nobody answers.
use rustix::process::{Pid, Signal, kill_process};
use std::{
    io::ErrorKind,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

#[allow(dead_code)]
#[path = "../src/test_bus.rs"]
mod test_bus;

/// Only reached when something is wrong; a loaded machine must not get there.
const DEADLINE: Duration = Duration::from_secs(60);

struct Daemon {
    process: Child,
    home: tempfile::TempDir,
}

impl Daemon {
    /// Without an address, the bus is a socket of the home of the daemon.
    fn start(home: tempfile::TempDir, bus: Option<&str>) -> Self {
        let path = home.path();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let silent = format!("unix:path={}", path.join("bus").display());
        let bus = bus.unwrap_or(&silent);
        let process = Command::new(env!("CARGO_BIN_EXE_bt-daemon"))
            .arg("daemon")
            .env_clear()
            .env("HOME", path)
            .env("XDG_RUNTIME_DIR", path)
            .env("DBUS_SESSION_BUS_ADDRESS", bus)
            .env("DBUS_SYSTEM_BUS_ADDRESS", bus)
            .env("PIPEWIRE_REMOTE", path.join("pipewire"))
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(path.join("log")).unwrap())
            .spawn()
            .unwrap();
        Self { process, home }
    }

    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.process), signal).unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.home.path().join("log")).unwrap()
    }

    /// Who comes to `door`, before the daemon ends.
    fn arrives_at(&mut self, door: &UnixListener) -> UnixStream {
        door.set_nonblocking(true).unwrap();
        self.until(|_| match door.accept() {
            Ok((guest, _)) => Some(guest),
            Err(error) if error.kind() == ErrorKind::WouldBlock => None,
            Err(error) => panic!("{error}"),
        })
    }

    fn until<T>(&mut self, mut done: impl FnMut(&mut Self) -> Option<T>) -> T {
        let since = Instant::now();
        loop {
            if let Some(done) = done(self) {
                return done;
            }
            assert!(since.elapsed() < DEADLINE, "{}", self.log());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn end(&mut self) -> ExitStatus {
        self.until(|daemon| daemon.process.try_wait().unwrap())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn listen(home: &Path, name: &str) -> UnixListener {
    UnixListener::bind(home.join(name)).unwrap()
}

/// The daemon waits for its bus. Nothing has begun that would need a clean-up, so the
/// signal ends it without an error.
#[test]
fn a_signal_ends_a_start_that_waits() {
    for signal in [Signal::TERM, Signal::INT] {
        let home = tempfile::tempdir().unwrap();
        let bus = listen(home.path(), "bus");
        let mut daemon = Daemon::start(home, None);
        let _held = daemon.arrives_at(&bus);
        daemon.signal(signal);
        let status = daemon.end();
        assert!(status.success(), "{signal:?}: {status}\n{}", daemon.log());
        assert!(!daemon.log().contains("bt-daemon started"));
    }
}

/// The daemon stops, and waits for an answer of PipeWire. A second signal changes nothing:
/// the clean-up of the first one goes on to its end.
#[test]
fn a_second_signal_does_not_cut_off_the_stop() {
    let bus = test_bus::Bus::new();
    let home = tempfile::tempdir().unwrap();
    let pipewire = listen(home.path(), "pipewire");
    let mut daemon = Daemon::start(home, Some(&bus.address));
    // The one that watches, and the one that asks what there is.
    let guests = [(); 2].map(|()| daemon.arrives_at(&pipewire));
    daemon.until(|daemon| daemon.log().contains("bt-daemon started").then_some(()));
    let socket = daemon.home.path().join("bt-daemon.sock");
    daemon.until(|_| socket.exists().then_some(()));
    daemon.signal(Signal::TERM);
    daemon.until(|_| (!socket.exists()).then_some(()));
    daemon.signal(Signal::TERM);
    std::thread::sleep(Duration::from_millis(300));
    let ended = daemon.process.try_wait().unwrap();
    assert!(ended.is_none(), "{ended:?}\n{}", daemon.log());
    drop((guests, pipewire));
    let status = daemon.end();
    assert!(status.success(), "{status}\n{}", daemon.log());
}

/// The journal gets all that the daemon writes, also the error that it ends with.
#[test]
fn an_error_that_ends_the_daemon_does_not_say_an_address() {
    const ADDRESS: &str = "02:00:00:00:00:01";
    let home = tempfile::Builder::new().prefix(ADDRESS).tempdir().unwrap();
    let state = home.path().join(".local/state/bt-daemon");
    std::fs::create_dir_all(&state).unwrap();
    // The error names the file.
    std::fs::write(state.join("runtime-state.json"), "torn").unwrap();
    let mut daemon = Daemon::start(home, None);
    let (status, log) = (daemon.end(), daemon.log());
    assert_eq!(status.code(), Some(1), "{log}");
    assert!(!log.contains(ADDRESS), "{log}");
    // In the log, and as the last word of a program.
    for line in ["terminated with an error", "Error: read and decode"] {
        assert!(log.contains(line), "{log}");
    }
    assert!(log.contains("/peer-"), "{log}");
}

/// An end without a failure stays an end. After one with a failure the unit never gives up,
/// and waits longer each time.
#[test]
fn the_unit_starts_it_again_for_as_long_as_it_takes() {
    let text = include_str!("../packaging/systemd/bt-daemon.service");
    let (unit, service) = text.split_once("[Service]\n").unwrap();
    let says = |section: &'static str, name| -> Vec<_> {
        let lines = section.lines();
        lines.filter(|line| line.starts_with(name)).collect()
    };
    assert_eq!(says(unit, "StartLimit"), ["StartLimitIntervalSec=0"]);
    assert_eq!(
        says(service, "Restart"),
        [
            "Restart=on-failure",
            "RestartSec=2",
            "RestartSteps=4",
            "RestartMaxDelaySec=30"
        ]
    );
    // Without it systemd does not hear of a healthy minute.
    assert_eq!(says(service, "NotifyAccess"), ["NotifyAccess=main"]);
}
