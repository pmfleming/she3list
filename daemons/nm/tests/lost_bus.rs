//! What systemd sees when the system bus is lost, on private buses and without systemd.
use std::{
    io::{BufRead as _, BufReader, Read as _},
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
    let folder = tempfile::tempdir().unwrap();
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
        .env("NM_DAEMON_STDERR_LOG", "info")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut daemon = Process(daemon);
    let mut said = BufReader::new(daemon.0.stderr.take().unwrap());
    let mut log = String::new();
    while !log.contains("nm-daemon D-Bus service started") {
        assert!(said.read_line(&mut log).unwrap() > 0, "it ended: {log}");
    }

    drop(system_bus);
    let lost = Instant::now();
    let status = loop {
        if let Some(status) = daemon.0.try_wait().unwrap() {
            break status;
        }
        assert!(lost.elapsed() < Duration::from_secs(60), "it goes on");
        std::thread::sleep(Duration::from_millis(20));
    };
    said.read_to_string(&mut log).unwrap();
    let mut report = daemon.0.stdout.take().unwrap();
    report.read_to_string(&mut log).unwrap();
    assert_eq!(status.code(), Some(1), "{log}");
    let why = "the connection to the system bus is lost";
    assert!(log.contains(why), "{log}");
}
