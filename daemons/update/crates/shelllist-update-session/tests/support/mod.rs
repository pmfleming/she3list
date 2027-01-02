use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use rustix::process::{Pid, Signal, kill_process};
use shelllist_daemon_core::socket::Refused;
use shelllist_update_store::public::{self, Ledger};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};
use update_api::{UpdateDaemon, runs::NotificationOwner};
use update_worker::job::{Job, Outcome, Phase, Status};

#[path = "../../../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
#[allow(dead_code, reason = "each test of a daemon uses its part of it")]
pub mod peer;
#[path = "../../../../../app/tests/support/private_bus.rs"]
pub mod private_bus;

pub use peer::PATIENCE;
pub type Peer = peer::Peer<UpdateDaemon>;

/// A refusal where a test expects an answer.
pub fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

/// Everything that the daemon sees, in one folder.
pub struct Place(pub tempfile::TempDir);

impl Place {
    pub fn new() -> Result<Self> {
        // The path of a socket is short, also where a build has a long one.
        let root = tempfile::Builder::new().prefix("ud-").tempdir_in("/tmp")?;
        for folder in ["run", "bin", "state", "rebuild", "home"] {
            fs::create_dir(root.path().join(folder))?;
        }
        fs::set_permissions(root.path().join("run"), fs::Permissions::from_mode(0o700))?;
        let place = Self(root);
        fs::copy(played_worker()?, place.worker())?;
        Ok(place)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    pub fn worker(&self) -> PathBuf {
        self.path("bin/update-worker")
    }

    pub fn socket(&self) -> PathBuf {
        self.path("run/update-daemon.sock")
    }

    /// What the worker does from now on.
    pub fn order(&self, what: &str) -> Result<()> {
        Ok(fs::write(self.path("bin/orders"), what)?)
    }

    /// The processes that were started to read.
    pub fn started(&self) -> Vec<i32> {
        let started = fs::read_to_string(self.path("bin/started")).unwrap_or_default();
        started.lines().filter_map(|it| it.parse().ok()).collect()
    }

    /// A run of the real worker, as root would have written it down.
    pub fn run(&self, phase: Phase, code: i32) -> Result<String> {
        let started = Status::start(&self.path("state"), &Job::CheckOnly)?;
        let (_held, mut status) = started.context("another run")?;
        status.notification_owner = NotificationOwner::Desktop;
        status.phase(phase)?;
        status.finish_report(Outcome::code(code))?;
        let run = public::history(&Ledger::of(&self.path("state")))?;
        let run = run.and_then(|runs| runs.into_iter().next());
        Ok(run.context("no run")?.job.id)
    }
}

fn played_worker() -> Result<PathBuf> {
    let profile = Path::new(env!("CARGO_BIN_EXE_update-daemon")).parent();
    let played = profile.context("no folder")?.join("examples/played-worker");
    ensure!(
        played.is_file(),
        "build the example `played-worker` before one test target alone"
    );
    // Cargo has written down what it was made from, and goes by the same times.
    let at = fs::metadata(&played)?.modified()?;
    let sources = fs::read_to_string(played.with_extension("d")).unwrap_or_default();
    for source in sources.split_whitespace().skip(1) {
        let changed = fs::metadata(source).and_then(|it| it.modified());
        ensure!(
            !changed.is_ok_and(|changed| changed > at),
            "the example `played-worker` is older than {source}: build it"
        );
    }
    Ok(played)
}

pub struct Session {
    pub place: Place,
    daemon: Child,
}

impl Session {
    pub async fn start() -> Result<Self> {
        Self::start_with(Place::new()?, |_| {}).await
    }

    /// With a run that had ended before the daemon started. Of one that is written later it
    /// hears a moment after that, and an answer in between does not have it.
    pub async fn start_after(phase: Phase, code: i32) -> Result<(Self, String)> {
        let place = Place::new()?;
        let run = place.run(phase, code)?;
        Ok((Self::start_with(place, |_| {}).await?, run))
    }

    pub async fn start_with(place: Place, more: impl FnOnce(&mut Command)) -> Result<Self> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_update-daemon"));
        command
            .arg("daemon")
            .env_clear()
            .env("PATH", place.path("bin"))
            .env("HOME", place.path("home"))
            .env("XDG_RUNTIME_DIR", place.path("run"))
            // Nothing of the desktop of whoever runs the tests.
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("BAR_DAEMON_UPDATE_DESKTOP", "0")
            .env("BAR_DAEMON_UPDATE_WORKER", place.worker())
            .env("BAR_DAEMON_UPDATE_STATE_DIR", place.path("state"))
            .env("BAR_DAEMON_REBUILD_STATE_DIR", place.path("rebuild"))
            .env("BAR_DAEMON_SHELLLIST", place.path("bin/shelllist"))
            .stdin(Stdio::null())
            .kill_on_drop(true);
        if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile);
        }
        more(&mut command);
        let daemon = command.spawn()?;
        let session = Self { place, daemon };
        until("the socket", || session.place.socket().exists()).await?;
        Ok(session)
    }

    pub async fn peer(&self) -> Result<Peer> {
        Peer::open(UpdateDaemon, &self.place.socket()).await
    }

    /// Asks it to end, and waits until it has.
    pub async fn shutdown(&mut self) -> Result<()> {
        self.tell_to_end()?;
        self.ended().await
    }

    pub fn tell_to_end(&self) -> Result<()> {
        let id = self.daemon.id().context("it has ended already")?;
        let id = Pid::from_raw(i32::try_from(id)?).context("no process")?;
        Ok(kill_process(id, Signal::TERM)?)
    }

    pub async fn ended(&mut self) -> Result<()> {
        let status = timeout(PATIENCE, self.daemon.wait()).await??;
        ensure!(status.success(), "{status}");
        ensure!(!self.place.socket().exists(), "the socket is left");
        Ok(())
    }
}

pub async fn until(what: &str, fits: impl Fn() -> bool) -> Result<()> {
    let wait = async {
        while !fits() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    let waited = timeout(PATIENCE, wait).await;
    waited.with_context(|| format!("{what} does not come"))
}

pub fn executable(path: &Path, text: &str) -> Result<()> {
    let shell = std::process::Command::new("sh")
        .args(["-c", "command -v sh"])
        .output()?;
    let shell = String::from_utf8(shell.stdout)?;
    fs::write(path, format!("#!{}\n{text}", shell.trim()))?;
    Ok(fs::set_permissions(
        path,
        fs::Permissions::from_mode(0o700),
    )?)
}
