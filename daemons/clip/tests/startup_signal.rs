//! A stop signal while the daemon still starts. The file that says whether to record is a
//! pipe here, so the start waits until somebody writes into it.
use std::{
    fs::{self, File, OpenOptions},
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use rustix::{
    fs::{CWD, FileType, Mode, OFlags, mknodat},
    process::{Pid, Signal, kill_process},
};

/// Only reached when something is wrong; a loaded machine must not get there.
const DEADLINE: Duration = Duration::from_secs(60);

/// What comes before the deadline.
fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(started.elapsed() < DEADLINE, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A daemon that has begun to read the pipe.
struct Held {
    daemon: Child,
    pipe: File,
    root: tempfile::TempDir,
}

impl Held {
    fn start() -> Self {
        let root = tempfile::Builder::new()
            .prefix("held-")
            .tempdir_in("/tmp")
            .unwrap();
        let path = |name: &str| root.path().join(name);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path("run"))
            .unwrap();
        fs::create_dir_all(path("state/clip-daemon")).unwrap();
        let recording = path("state/clip-daemon/recording");
        mknodat(CWD, &recording, FileType::Fifo, Mode::from(0o600), 0).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_clip-daemon"));
        command
            .arg("daemon")
            .env_clear()
            .env("HOME", root.path())
            .env("XDG_RUNTIME_DIR", path("run"))
            .env("XDG_STATE_HOME", path("state"))
            .env("XDG_DATA_HOME", path("data"))
            .env("XDG_CACHE_HOME", path("cache"))
            .stdout(Stdio::null())
            .stderr(File::create(log(root.path())).unwrap());
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        let daemon = command.spawn().unwrap();
        // It can only be opened like this when somebody reads.
        let flags = OFlags::NONBLOCK.bits() as i32;
        let pipe = until("the daemon reads what was chosen", || {
            let mut options = OpenOptions::new();
            options
                .write(true)
                .custom_flags(flags)
                .open(&recording)
                .ok()
        });
        Self { daemon, pipe, root }
    }

    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.daemon), signal).unwrap();
    }

    fn exit(&mut self) -> ExitStatus {
        until("the daemon ends", || self.daemon.try_wait().unwrap())
    }

    fn log(&self) -> String {
        fs::read_to_string(log(self.root.path())).unwrap()
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn log(root: &Path) -> PathBuf {
    root.join("log")
}

#[test]
fn a_signal_during_startup_is_kept_for_the_usual_clean_up() {
    for signal in [Signal::TERM, Signal::INT] {
        let mut held = Held::start();
        held.signal(signal);
        held.pipe.write_all(b"paused\n").unwrap();
        held.pipe = File::open("/dev/null").unwrap();
        let status = held.exit();
        let log = held.log();
        assert!(status.success(), "{signal:?}: {status}\n{log}");
        assert!(log.contains("clip-daemon started"), "{signal:?}: {log}");
        assert!(!held.root.path().join("run/clip-daemon.sock").exists());
    }
}

#[test]
fn a_signal_ends_a_stuck_startup() {
    let mut held = Held::start();
    held.signal(Signal::TERM);
    let status = held.exit();
    assert_eq!(status.code(), Some(1), "{status}: {}", held.log());
}
