//! What the real program says to systemd, and that nothing it starts can say it in its place.
//! Systemd is a socket of the test, and the home folder is made up.
use anyhow::{Context as _, Result, ensure};
use rustix::process::{Pid, Signal, kill_process};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_storage-daemon");

/// The daemon as its unit starts it, in a home with one project that Git is asked about.
struct Started {
    daemon: Child,
    systemd: UnixDatagram,
    home: tempfile::TempDir,
}

impl Started {
    fn new() -> Result<Self> {
        let home = tempfile::Builder::new().prefix("storage-").tempdir()?;
        let path = |name: &str| home.path().join(name);
        for folder in [
            "run",
            "bin",
            "Projects/one/.git",
            "Projects/one/target/debug/deps",
        ] {
            fs::create_dir_all(path(folder))?;
        }
        fs::set_permissions(path("run"), PermissionsExt::from_mode(0o700))?;
        for (file, text) in [
            ("Projects/one/.git/HEAD", "ref: refs/heads/main\n"),
            ("Projects/one/target/debug/.cargo-lock", ""),
            ("Projects/one/target/debug/deps/artifact", "artifact"),
        ] {
            fs::write(path(file), text)?;
        }
        // Nothing is tracked. It writes down what it was given.
        let saw = path("saw");
        let git = format!(
            "#!/bin/sh\nprintf %s \"${{NOTIFY_SOCKET-nothing}}\" > '{}'\n",
            saw.display()
        );
        fs::write(path("bin/git"), git)?;
        fs::set_permissions(path("bin/git"), PermissionsExt::from_mode(0o700))?;
        let (own, projects) = (home.path().display(), path("Projects"));
        let config = format!(
            r#"{{"home":"{own}","workspace_roots":["{}"],"agent_scratch":null}}"#,
            projects.display()
        );
        fs::write(path("config.json"), config)?;
        let systemd = UnixDatagram::bind(path("notify"))?;
        let daemon = command(&home, "daemon")?
            .env("NOTIFY_SOCKET", path("notify"))
            .stdout(Stdio::null())
            .stderr(fs::File::create(path("log"))?)
            .spawn()?;
        let started = Self {
            daemon,
            systemd,
            home,
        };
        let begun = Instant::now();
        while !started.path("run/storage-daemon.sock").exists() {
            let waited = begun.elapsed() < Duration::from_secs(30);
            ensure!(waited, "{}", fs::read_to_string(started.path("log"))?);
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(started)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.path().join(name)
    }

    fn hears(&self, within: Duration) -> Result<Option<Vec<u8>>> {
        self.systemd.set_read_timeout(Some(within))?;
        let mut message = [0; 64];
        match self.systemd.recv(&mut message) {
            Ok(length) => Ok(Some(message[..length].to_vec())),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn ends(&mut self) -> Result<()> {
        ensure!(self.daemon.try_wait()?.is_none(), "it has failed");
        kill_process(Pid::from_child(&self.daemon), Signal::TERM)?;
        ensure!(self.daemon.wait()?.success(), "it ended with an error");
        Ok(())
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn command(home: &tempfile::TempDir, word: &str) -> Result<Command> {
    let path = |name: &str| home.path().join(name);
    let usual = std::env::var_os("PATH").context("no PATH")?;
    let paths = std::iter::once(path("bin")).chain(std::env::split_paths(&usual));
    let mut command = Command::new(PROGRAM);
    command
        .arg(word)
        .env("PATH", std::env::join_paths(paths)?)
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", path("run"))
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
        .env("STORAGE_DAEMON_CONFIG", path("config.json"))
        .env_remove("NOTIFY_SOCKET")
        .env_remove("RUST_LOG")
        .stdin(Stdio::null());
    Ok(command)
}

#[test]
fn git_cannot_speak_to_systemd_for_the_daemon() -> Result<()> {
    let mut started = Started::new()?;
    let scan = command(&started.home, "scan")?.output()?;
    ensure!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    assert_eq!(fs::read_to_string(started.path("saw"))?, "nothing");
    assert_eq!(started.hears(Duration::from_millis(50))?, None, "too early");
    started.ends()
}

/// The next failure then counts as the first, and systemd waits 2 seconds again.
#[test]
#[ignore = "lasts more than a minute"]
fn a_healthy_minute_is_told_once() -> Result<()> {
    let mut started = Started::new()?;
    let begun = Instant::now();
    let told = started.hears(Duration::from_secs(90))?;
    assert_eq!(told.as_deref(), Some(&b"RESTART_RESET=1"[..]));
    let after = begun.elapsed();
    ensure!(after > Duration::from_secs(55), "after {after:?}");
    assert_eq!(started.hears(Duration::from_secs(5))?, None, "told twice");
    started.ends()
}
