//! What systemd sees when the system bus is lost, on private buses and without systemd.
use nm_api::NmDaemon;
use shelllist_daemon_core::{BlockingCaller, api::Daemon as _};
use std::{
    io::{BufRead as _, BufReader, Read as _},
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// Ends with the test, also when that fails.
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Only reached when something is wrong; a loaded machine must not get there.
const DEADLINE: Duration = Duration::from_secs(60);

/// All that a daemon that has ended wrote.
fn said(daemon: &mut Process) -> String {
    let mut text = String::new();
    let mut output = daemon.0.stdout.take().unwrap();
    output.read_to_string(&mut text).unwrap();
    let mut log = daemon.0.stderr.take().unwrap();
    log.read_to_string(&mut text).unwrap();
    text
}

fn bus(folder: &Path, name: &str) -> (Process, String) {
    let config = folder.join("bus.conf");
    std::fs::write(
        &config,
        include_str!("../../../framework/crates/shelllist-daemon-tokio/tests/session.conf"),
    )
    .unwrap();
    let address = format!("unix:path={}", folder.join(name).display());
    let mut bus = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", config.display()))
        .arg(format!("--address={address}"))
        .args(["--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon is required for this test");
    let mut ready = String::new();
    let output = bus.stdout.take().unwrap();
    BufReader::new(output).read_line(&mut ready).unwrap();
    (Process(bus), address)
}

/// The unit has `Restart=on-failure`: an end without a failure would be the last one.
#[test]
fn a_lost_system_bus_is_a_failure_of_the_process() {
    // The daemon takes no other folder for its socket.
    let private = std::fs::Permissions::from_mode(0o700);
    let folder = tempfile::Builder::new()
        .permissions(private)
        .tempdir()
        .unwrap();
    let (_session_bus, session) = bus(folder.path(), "session");
    let (system_bus, system) = bus(folder.path(), "system");
    let daemon = Command::new(env!("CARGO_BIN_EXE_nm-daemon"))
        .arg("daemon")
        .env_clear()
        .env("HOME", folder.path())
        .env("XDG_RUNTIME_DIR", folder.path())
        .env("XDG_STATE_HOME", folder.path().join("state"))
        .env("XDG_CONFIG_HOME", folder.path().join("config"))
        .env("XDG_CACHE_HOME", folder.path().join("cache"))
        .env("DBUS_SESSION_BUS_ADDRESS", session)
        .env("DBUS_SYSTEM_BUS_ADDRESS", system)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut daemon = Process(daemon);
    let started = Instant::now();
    let socket = folder.path().join(format!("{}.sock", NmDaemon::SOCKET));
    // It listens before it has asked for the bus, and says who it is once it serves.
    while BlockingCaller::connect(NmDaemon, &socket, DEADLINE).is_err() {
        let ended = daemon.0.try_wait().unwrap();
        assert!(ended.is_none(), "{}", said(&mut daemon));
        assert!(started.elapsed() < DEADLINE, "it does not start");
        std::thread::sleep(Duration::from_millis(5));
    }

    drop(system_bus);
    let lost = Instant::now();
    let status = loop {
        if let Some(status) = daemon.0.try_wait().unwrap() {
            break status;
        }
        assert!(lost.elapsed() < DEADLINE, "it goes on");
        std::thread::sleep(Duration::from_millis(20));
    };
    let log = said(&mut daemon);
    assert_eq!(status.code(), Some(1), "{log}");
    let why = "the connection to the system bus is lost";
    assert!(log.contains(why), "{log}");
}

/// An end without a failure stays an end. After one with a failure the unit never gives up,
/// and waits longer each time.
#[test]
fn the_unit_starts_it_again_for_as_long_as_it_takes() {
    let user = include_str!("../packaging/systemd/nm-daemon.service");
    let system = include_str!("../packaging/systemd/nm-cast-policy.service");
    // Without the last one systemd does not hear of a healthy minute. The policy does not tell.
    for (text, access) in [(user, &["NotifyAccess=main"][..]), (system, &[])] {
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
        assert_eq!(says(service, "NotifyAccess"), access);
    }
}
