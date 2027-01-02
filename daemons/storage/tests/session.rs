//! The daemon as it runs in a session: the real program, over its socket, with a made-up
//! home folder.
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
#[expect(dead_code, reason = "this daemon has no stream")]
mod peer;
#[path = "support/systemd.rs"]
mod systemd;

use anyhow::{Context as _, Result, ensure};
use peer::PATIENCE;
use rustix::process::{Pid, Signal, kill_process};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    api::Daemon as _,
    field_name,
    socket::{NotDone, Refused, Rule},
};
use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    time::{Duration, Instant},
};
use storage_api::{
    StorageDaemon,
    model::{
        BegunBy, Candidate, Category, Doing, Held, Kind, Policy, Reason, Run, State, Trigger,
        Usage, WaitsFor, Work,
    },
    params::{CleanParams, MOST_OWNERS},
    refusals::{Busy, NotCleaned},
    storage::{Cancel, Clean, History, Inventory, Scan, SetPolicy, State as GetState},
};
use storage_daemon::model::{Config, Snapshot, now};

use systemd::{Says, Systemd};

type Peer = peer::Peer<StorageDaemon>;

const PROGRAM: &str = env!("CARGO_BIN_EXE_storage-daemon");
const SESSION: &str = "0b5e7c1a-1111-4222-8333-944455556666";
/// Files that take longer to remove than it takes to see that the first one has gone.
const MANY: usize = 20_000;

/// For a piece of work, which looks at every process of this machine: on a busy one that takes
/// a while.
const WORK: Duration = Duration::from_secs(90);

/// Ends with the test, also with one that fails.
struct Process(Child);

impl Process {
    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.0), signal).unwrap();
    }

    /// To the daemon and not to the strace around it, which keeps a signal to itself.
    fn signal_child(&self, signal: Signal) -> Result<()> {
        let id = self.0.id();
        let children = fs::read_to_string(format!("/proc/{id}/task/{id}/children"))?;
        let child = children.split_whitespace().next().context("no child")?;
        let child = Pid::from_raw(child.parse()?).context("no child")?;
        Ok(kill_process(child, signal)?)
    }

    async fn ended(&mut self) -> Result<ExitStatus> {
        let started = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            ensure!(started.elapsed() < WORK, "it does not end");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How the daemon keeps a file.
#[derive(Serialize, Deserialize)]
struct File<T> {
    format: u32,
    is: T,
}

/// A home folder with two agent sessions, and a place for the socket. There is a project with
/// a cache too, and Git looks at that only as long as it is not held.
struct Home {
    _root: tempfile::TempDir,
    config: Config,
    _turn: Turn,
}

/// The daemon gives who reads from it five seconds for a frame. What sends the largest ones does
/// not share the machine with the other tests here.
static TURNS: RwLock<()> = RwLock::new(());
enum Turn {
    Together {
        _turn: RwLockReadGuard<'static, ()>,
    },
    Alone {
        _turn: RwLockWriteGuard<'static, ()>,
    },
}

impl Home {
    fn new() -> Result<Self> {
        let turn = TURNS.read().unwrap_or_else(PoisonError::into_inner);
        Self::with(Turn::Together { _turn: turn })
    }

    fn alone() -> Result<Self> {
        let turn = TURNS.write().unwrap_or_else(PoisonError::into_inner);
        Self::with(Turn::Alone { _turn: turn })
    }

    fn with(turn: Turn) -> Result<Self> {
        let root = tempfile::Builder::new().prefix("storage-").tempdir()?;
        let home = root.path().canonicalize()?;
        let uid = rustix::process::getuid().as_raw();
        let config = Config {
            home: home.clone(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            policy: Policy::default(),
            agent_scratch: Some(home.join(format!("t/claude-{uid}"))),
            state_directory: None,
        };
        let made = Self {
            _root: root,
            config,
            _turn: turn,
        };
        fs::create_dir(made.path("run"))?;
        fs::set_permissions(made.path("run"), fs::Permissions::from_mode(0o700))?;
        made.write("t", &made.agent_session().join("scratchpad/notes.md"), 9000)?;
        for project in 0..20 {
            let project = made.path("Projects").join(project.to_string());
            made.write("ref: refs/heads/main\n", &project.join(".git/HEAD"), 1)?;
            made.write("", &project.join("target/debug/.cargo-lock"), 0)?;
            made.write("artifact", &project.join("target/debug/deps/artifact"), 1)?;
        }
        // Nothing is tracked. It says that it was asked, and waits while it is held.
        let git = made.path("bin/git");
        made.write(
            &format!(
                "#!/bin/sh\n: > '{}'\nwhile [ -e '{}' ]; do sleep 0.02; done\n",
                made.path("asked").display(),
                made.path("held").display()
            ),
            &git,
            1,
        )?;
        fs::set_permissions(&git, fs::Permissions::from_mode(0o700))?;
        made.configure()?;
        Ok(made)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.config.home.join(name)
    }

    fn agent_session(&self) -> PathBuf {
        let root = self.config.agent_scratch.as_ref().unwrap();
        root.join("-p").join(SESSION)
    }

    fn write(&self, text: &str, path: &Path, times: usize) -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        Ok(fs::write(path, text.repeat(times))?)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "Nix writes the configuration as JSON"
    )]
    fn configuration(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.config)?)
    }

    fn configure(&self) -> Result<()> {
        Ok(fs::write(self.path("config.json"), self.configuration()?)?)
    }

    fn command(&self, word: Option<&str>) -> Command {
        let mut command = Command::new(PROGRAM);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let paths = std::iter::once(self.path("bin")).chain(std::env::split_paths(&path));
        command
            .args(word)
            .env("PATH", std::env::join_paths(paths).unwrap())
            .env("HOME", &self.config.home)
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", self.bus().display()),
            )
            .env("STORAGE_DAEMON_CONFIG", self.path("config.json"))
            .env_remove("RUST_LOG")
            .stdin(Stdio::null());
        command
    }

    /// Runs to its end.
    fn run(&self, word: &str) -> Result<Output> {
        Ok(self.command(Some(word)).output()?)
    }

    /// Runs it where no file can become larger than a few kilobytes, as if the disk were
    /// full for anything more than that.
    fn spawn_short_of_space(&self) -> Result<Process> {
        let usual = self.command(None);
        let mut command = Command::new("sh");
        command
            .args(["-c", "trap '' XFSZ; ulimit -f 4; exec \"$0\"", PROGRAM])
            .envs(
                usual
                    .get_envs()
                    .filter_map(|(name, value)| Some((name, value?))),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(Process(command.spawn()?))
    }

    /// Runs it with a fault in its system calls, which are in the file `calls`. `None`, with
    /// a word about it, where no program can look into another one.
    fn spawn_with(&self, fault: &str) -> Result<Option<Process>> {
        let strace = || {
            let mut strace = Command::new("strace");
            strace.args(["-f", "--seccomp-bpf", "-qqq", "--kill-on-exit", "-o"]);
            strace.arg(self.path("calls"));
            strace
        };
        let allowed = strace().arg("true").output();
        if !allowed.is_ok_and(|it| it.status.success()) {
            println!("SKIPPED: there is no strace here, or it may not trace");
            return Ok(None);
        }
        let usual = self.command(None);
        let calls = fault.split(':').next().unwrap();
        let environment = usual.get_envs();
        // It is the parent of the daemon, and ends with it.
        let mut command = strace();
        command
            .args([format!("--trace={calls}"), format!("--inject={fault}")])
            .arg("--interruptible=never")
            .arg(PROGRAM)
            .envs(environment.filter_map(|(name, value)| Some((name, value?))))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(Some(Process(command.spawn()?)))
    }

    /// Gives the agent session so many files that removing them takes a while.
    fn fill_agent_session(&self) -> Result<()> {
        let folder = self.agent_session().join("scratchpad");
        for number in 0..MANY {
            fs::write(folder.join(format!("{number:05}")), "")?;
        }
        Ok(())
    }

    /// How many files there still are of the agent session that was taken out to go.
    fn left_of_agent_session(&self) -> Result<usize> {
        let removals = self.state().join("removals");
        let mut left = 0;
        for entry in fs::read_dir(removals)?.flatten() {
            if entry.path().extension().is_some_and(|it| it == "gone") {
                left += fs::read_dir(entry.path().join("scratchpad"))?.count();
            }
        }
        Ok(left)
    }

    /// Waits until the agent session has gone from its place and some of its files for good.
    async fn going(&self) -> Result<()> {
        gone(&self.agent_session()).await?;
        let started = Instant::now();
        while !(1..=MANY).contains(&self.left_of_agent_session()?) {
            ensure!(started.elapsed() < PATIENCE, "nothing goes");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        Ok(())
    }

    fn state(&self) -> PathBuf {
        self.path(".local/state/she3list-storage")
    }

    /// What the daemon has kept in this file.
    #[expect(
        clippy::disallowed_methods,
        reason = "the state is JSON for now (job 12)"
    )]
    fn kept<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let path = self.state().join(name);
        if !path.exists() {
            return Ok(None);
        }
        let file: File<T> = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(file.format == 3, "another format");
        Ok(Some(file.is))
    }

    /// As if the daemon had kept it, before there is one.
    #[expect(
        clippy::disallowed_methods,
        reason = "the state is JSON for now (job 12)"
    )]
    fn keep<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let mark = self.state().join("she3list-storage-format");
        self.write("she3list-storage 3\n", &mark, 1)?;
        let file = File {
            format: 3,
            is: value,
        };
        Ok(fs::write(
            self.state().join(name),
            serde_json::to_vec(&file)?,
        )?)
    }

    fn history(&self) -> Result<Vec<Run>> {
        Ok(self.kept("history.json")?.unwrap_or_default())
    }

    fn snapshot(&self) -> Result<Snapshot> {
        self.kept("snapshot.json")?.context("no inventory")
    }

    /// Runs it as the unit does, without a word.
    fn spawn(&self) -> Result<Process> {
        let path = self.path("log");
        let log = fs::File::options().create(true).append(true).open(path)?;
        let mut command = self.command(None);
        Ok(Process(command.stdout(Stdio::null()).stderr(log).spawn()?))
    }

    /// Where the session bus is, if there is one.
    fn bus(&self) -> PathBuf {
        self.path("run/bus")
    }

    async fn systemd(&self, says: Says) -> Result<Systemd> {
        Systemd::start(&self.bus(), says).await
    }

    fn socket(&self) -> PathBuf {
        self.path("run")
            .join(format!("{}.sock", StorageDaemon::SOCKET))
    }

    async fn peer(&self) -> Result<Peer> {
        let started = Instant::now();
        loop {
            match Peer::open(StorageDaemon, &self.socket()).await {
                Ok(peer) => return Ok(peer),
                Err(error) => {
                    let log = || fs::read_to_string(self.path("log")).unwrap_or_default();
                    ensure!(started.elapsed() < PATIENCE, "{error:#}\n{}", log());
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn start(&self) -> Result<(Process, Peer)> {
        let daemon = self.spawn()?;
        Ok((daemon, self.peer().await?))
    }

    /// From now on an inventory does not come to its end.
    fn hold(&self) -> Result<()> {
        let _ = fs::remove_file(self.path("asked"));
        Ok(fs::write(self.path("held"), "")?)
    }

    async fn held(&self) -> Result<()> {
        let started = Instant::now();
        while !self.path("asked").exists() {
            ensure!(
                started.elapsed() < PATIENCE,
                "nothing looks at the projects"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    }

    fn release(&self) -> Result<()> {
        Ok(fs::remove_file(self.path("held"))?)
    }
}

async fn settled(peer: &mut Peer) -> Result<State> {
    settled_within(peer, WORK).await
}

async fn settled_within(peer: &mut Peer, patience: Duration) -> Result<State> {
    let started = Instant::now();
    loop {
        let state = state_of(peer).await?;
        if state.work.is_none() {
            return Ok(state);
        }
        ensure!(started.elapsed() < patience, "{:?} goes on", state.work);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn gone(path: &Path) -> Result<()> {
    let started = Instant::now();
    while path.exists() {
        ensure!(started.elapsed() < PATIENCE, "{} stays", path.display());
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    Ok(())
}

/// Measures, and says what a cleanup of the agent session has to name.
async fn measured(home: &Home, peer: &mut Peer) -> Result<CleanParams> {
    peer.call::<Scan>(&()).await?.unwrap();
    let state = settled(peer).await?;
    ensure!(state.error.is_none(), "{:?}", state.error);
    Ok(CleanParams {
        revision: state.inventory.context("no inventory")?,
        owners: Some(vec![home.agent_session()]),
    })
}

async fn state_of(peer: &mut Peer) -> Result<State> {
    Ok(peer.call::<GetState>(&()).await?.unwrap())
}

async fn end(mut daemon: Process) -> Result<()> {
    daemon.signal(Signal::TERM);
    let status = daemon.ended().await?;
    ensure!(status.success(), "{status}");
    Ok(())
}

#[tokio::test]
async fn every_method_does_what_it_says() -> Result<()> {
    let home = Home::new()?;
    let (daemon, mut peer) = home.start().await?;
    // Nothing is known, nothing goes on, and nothing is switched on.
    let state = state_of(&mut peer).await?;
    assert_eq!(state.policy, Policy::default());
    assert!(state.live.is_some_and(|live| live.total > 0));
    assert_eq!((state.work, state.error), (None, None));
    assert_eq!((state.inventory, state.last_run), (None, None));
    assert_eq!(peer.call::<Inventory>(&()).await?, Ok(None));
    assert_eq!(peer.call::<History>(&()).await?, Ok(vec![]));
    assert_eq!(peer.call::<Cancel>(&()).await?, Ok(false));
    // What is measured is there to read, and a policy makes another plan of it.
    assert_eq!(peer.call::<Scan>(&()).await?, Ok(()));
    let first = settled(&mut peer).await?;
    assert_eq!(first.error, None);
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    let inventory = inventory.context("no inventory")?;
    assert!(inventory.complete, "{:?}", inventory.errors);
    assert_eq!(first.inventory.as_ref(), Some(&inventory.revision));
    assert_eq!(inventory.candidates.len(), 21);
    let policy = Policy {
        retention_days: 20,
        ..Policy::default()
    };
    let saved = peer.call::<SetPolicy>(&policy).await?;
    assert_eq!(saved, Ok(policy.clone()));
    let planned = state_of(&mut peer).await?;
    assert_eq!(planned.policy, policy);
    assert!(planned.inventory.is_some() && planned.inventory != first.inventory);
    // What is named goes, and only that.
    let agents = home.agent_session();
    let asked = CleanParams {
        revision: planned.inventory.unwrap(),
        owners: Some(vec![agents.clone()]),
    };
    assert_eq!(peer.call::<Clean>(&asked).await?, Ok(()));
    let after = settled(&mut peer).await?;
    assert!(!agents.exists());
    let history = peer.call::<History>(&()).await?.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(after.last_run.as_ref(), Some(&history[0].id));
    let run = (history[0].trigger, history[0].removed, history[0].skipped);
    assert_eq!(run, (Trigger::Manual, 1, 0), "{:?}", history[0]);
    let left = peer.call::<Inventory>(&()).await?.unwrap();
    assert_eq!(left.context("no inventory")?.candidates.len(), 20);
    end(daemon).await?;
    // The next daemon knows all of it.
    let (daemon, mut peer) = home.start().await?;
    let state = state_of(&mut peer).await?;
    assert_eq!(state.policy, policy);
    assert_eq!(state.inventory, after.inventory);
    assert_eq!(peer.call::<History>(&()).await?, Ok(history));
    end(daemon).await
}

#[tokio::test]
async fn what_breaks_a_rule_or_is_not_what_was_shown_is_refused() -> Result<()> {
    let home = Home::new()?;
    let (daemon, mut peer) = home.start().await?;
    let changed = Err(Refused::Said(NotCleaned::PreviewChanged));
    let any = CleanParams::all("made up");
    assert_eq!(peer.call::<Clean>(&any).await?, changed);
    peer.call::<Scan>(&()).await?.unwrap();
    let revision = settled(&mut peer).await?.inventory.unwrap();
    assert_eq!(peer.call::<Clean>(&any).await?, changed);
    let owner = home.path("Projects/nobody");
    for (owners, expected) in [
        (
            vec![],
            Refused::Invalid {
                field: field_name!("owners"),
                rule: Rule::Empty,
            },
        ),
        (
            vec![owner.clone(); MOST_OWNERS + 1],
            Refused::Invalid {
                field: field_name!("owners"),
                rule: Rule::Length {
                    least: 1,
                    most: MOST_OWNERS as u32,
                },
            },
        ),
        (
            vec![owner.clone()],
            Refused::Said(NotCleaned::UnknownOwner { owner }),
        ),
    ] {
        let asked = CleanParams {
            revision: revision.clone(),
            owners: Some(owners),
        };
        assert_eq!(peer.call::<Clean>(&asked).await?, Err(expected));
    }
    // A number out of its range, one that does not go with another, a list that is too
    // long and a path that is none. All of them would switch something on.
    let armed = Policy {
        auto_enabled: true,
        ..Policy::default()
    };
    for (policy, field, rule) in [
        (
            Policy {
                warm_hours: 0,
                ..armed.clone()
            },
            field_name!("warm_hours"),
            Rule::Range {
                least: 1,
                most: 720,
            },
        ),
        (
            Policy {
                target_free_gib: 50,
                ..armed.clone()
            },
            field_name!("target_free_gib"),
            Rule::Against {
                other: field_name!("min_free_gib"),
            },
        ),
        (
            Policy {
                excluded_projects: vec!["/kept".into(); 129],
                ..armed.clone()
            },
            field_name!("excluded_projects"),
            Rule::Length {
                least: 0,
                most: 128,
            },
        ),
        (
            Policy {
                excluded_projects: vec!["/kept/../other".into()],
                ..armed
            },
            field_name!("excluded_projects"),
            Rule::Form,
        ),
    ] {
        let refused = Err(Refused::Invalid { field, rule });
        assert_eq!(peer.call::<SetPolicy>(&policy).await?, refused);
    }
    let state = state_of(&mut peer).await?;
    assert_eq!(state.policy, Policy::default());
    assert_eq!((state.work, state.inventory), (None, Some(revision)));
    assert!(peer.call::<History>(&()).await?.unwrap().is_empty());
    end(daemon).await
}

#[tokio::test]
async fn work_goes_on_without_its_caller_until_somebody_cancels_it() -> Result<()> {
    let home = Home::new()?;
    let (daemon, mut first) = home.start().await?;
    home.hold()?;
    first.call::<Scan>(&()).await?.unwrap();
    home.held().await?;
    // Who began it has gone. It is nobody's own.
    drop(first);
    let mut peer = home.peer().await?;
    let work = Work {
        doing: Doing::Inventory,
        begun_by: BegunBy::Person,
    };
    assert_eq!(state_of(&mut peer).await?.work, Some(work));
    let running = Err(Refused::Said(Busy::Running));
    assert_eq!(peer.call::<Scan>(&()).await?, running);
    let policy = peer.call::<SetPolicy>(&Policy::default()).await?;
    assert_eq!(policy, Err(Refused::Said(Busy::Running)));
    assert_eq!(
        peer.call::<Clean>(&CleanParams::all("any")).await?,
        Err(Refused::Said(NotCleaned::Running))
    );
    // The command says the same, and ends nothing.
    let second = home.run("scan")?;
    let said = String::from_utf8_lossy(&second.stderr).into_owned();
    assert!(
        !second.status.success() && said.contains("under way already"),
        "{said}"
    );
    assert_eq!(peer.call::<Cancel>(&()).await?, Ok(true));
    home.release()?;
    let state = settled(&mut peer).await?;
    assert_eq!(state.error, None);
    // As much as was measured is kept, and it says that it is not everything.
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert!(inventory.is_some_and(|it| !it.complete));
    assert_eq!(peer.call::<Cancel>(&()).await?, Ok(false));
    assert_eq!(peer.call::<Scan>(&()).await?, Ok(()));
    let complete = settled(&mut peer).await?.inventory;
    assert_ne!(complete, state.inventory);
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert!(inventory.is_some_and(|it| it.complete));
    end(daemon).await
}

#[tokio::test]
async fn a_cleanup_that_is_cancelled_stops_and_one_that_names_the_same_finishes_it() -> Result<()> {
    let home = Home::new()?;
    home.fill_agent_session()?;
    let (daemon, mut peer) = home.start().await?;
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    home.going().await?;
    assert_eq!(peer.call::<Cancel>(&()).await?, Ok(true));
    let state = settled(&mut peer).await?;
    let run = peer.call::<History>(&()).await?.unwrap().remove(0);
    assert!(run.cancelled && !run.timed_out, "{run:?}");
    let left = home.left_of_agent_session()?;
    assert!(left > 0 && left <= MANY, "{left} {run:?}");
    assert_eq!(run.partial, [home.agent_session()]);
    assert_eq!(state.leftovers.len(), 1);
    let leftover = &state.leftovers[0];
    assert_eq!(leftover.path, Some(home.agent_session()));
    assert_eq!(leftover.waits_for, WaitsFor::Request);
    // Nothing more goes with a cleanup of somebody else's.
    let asked = measured(&home, &mut peer).await?;
    let other = CleanParams {
        owners: Some(vec![home.path("Projects/1")]),
        ..asked.clone()
    };
    peer.call::<Clean>(&other).await?.unwrap();
    let state = settled(&mut peer).await?;
    assert_eq!(home.left_of_agent_session()?, left);
    // A pin on where it was holds it, and that shows at once.
    let pin = Policy {
        excluded_projects: vec![home.agent_session()],
        ..Policy::default()
    };
    peer.call::<SetPolicy>(&pin).await?.unwrap();
    let pinned = state_of(&mut peer).await?;
    assert_eq!(pinned.leftovers[0].waits_for, WaitsFor::Unpinning);
    assert_eq!(pinned.leftovers[0].at, state.leftovers[0].at);
    peer.call::<SetPolicy>(&Policy::default()).await?.unwrap();
    // No inventory has the session any more. It can be named all the same, and then it goes.
    let asked = measured(&home, &mut peer).await?;
    let inventory = peer.call::<Inventory>(&()).await?.unwrap().unwrap();
    let session = home.agent_session();
    assert!(!inventory.candidates.iter().any(|it| it.path == session));
    peer.call::<Clean>(&asked).await?.unwrap();
    let state = settled(&mut peer).await?;
    let left = home.left_of_agent_session()?;
    assert_eq!((left, state.leftovers), (0, vec![]));
    end(daemon).await
}

#[tokio::test]
async fn a_stop_during_a_cleanup_ends_it_and_begins_no_other_one() -> Result<()> {
    let home = Home::new()?;
    home.fill_agent_session()?;
    let (daemon, mut peer) = home.start().await?;
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    peer.call::<SetPolicy>(&armed).await?.unwrap();
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    home.going().await?;
    end(daemon).await?;
    let left = home.left_of_agent_session()?;
    let history = home.history()?;
    assert_eq!(history.len(), 1, "{history:?}");
    let run = &history[0];
    assert!(run.trigger == Trigger::Manual && run.cancelled, "{run:?}");
    assert!(left > 0 && left <= MANY, "{left} {run:?}");
    // The next daemon knows what was left, and leaves it while nothing permits a cleanup.
    let (daemon, mut peer) = home.start().await?;
    assert_eq!(state_of(&mut peer).await?.leftovers.len(), 1);
    let off = peer.call::<SetPolicy>(&Policy::default()).await?;
    assert_eq!(off, Ok(Policy::default()));
    end(daemon).await?;
    assert_eq!(home.left_of_agent_session()?, left);
    // Nor does the next end that may clean touch it: it is of an agent session.
    let _systemd = home.systemd(Says::Job(Some("stop"))).await?;
    let (daemon, mut peer) = home.start().await?;
    peer.call::<SetPolicy>(&armed).await?.unwrap();
    end(daemon).await?;
    assert_eq!(home.history()?.len(), 2);
    assert_eq!(home.left_of_agent_session()?, left);
    Ok(())
}

/// The sandbox of a unit can take a system call away. Then nothing is removed in a less certain
/// way, and the daemon says so once and not at every turn.
#[tokio::test]
async fn without_the_calls_that_keep_a_removal_in_its_folder_nothing_is_removed() -> Result<()> {
    nothing_without("openat2:error=ENOSYS", "openat2").await
}
/// It is there, and does not know what it is asked for. That shows only with something real.
#[tokio::test]
async fn without_a_rename_that_replaces_nothing_nothing_is_removed() -> Result<()> {
    nothing_without("renameat2:error=EINVAL:when=2+", "renameat2").await?;
    nothing_without("renameat2:error=ENOSYS", "renameat2").await
}
#[tokio::test]
async fn without_a_link_to_write_down_what_it_is_nothing_is_removed() -> Result<()> {
    nothing_without("symlinkat,symlink:error=EPERM", "symlink").await
}
#[tokio::test]
async fn without_the_mount_of_a_file_nothing_is_removed() -> Result<()> {
    nothing_without("statx:error=ENOSYS", "statx").await
}
async fn nothing_without(fault: &str, call: &str) -> Result<()> {
    let home = Home::new()?;
    let _systemd = home.systemd(Says::Job(Some("stop"))).await?;
    let Some(mut daemon) = home.spawn_with(fault)? else {
        return Ok(());
    };
    let mut peer = home.peer().await?;
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    assert_eq!(peer.call::<SetPolicy>(&armed).await?, Ok(armed));
    let asked = measured(&home, &mut peer).await?;
    let state = state_of(&mut peer).await?;
    let why = state.cannot_clean.context("it says nothing")?;
    assert!(why.contains(call), "{why}");
    assert_eq!((state.at_shutdown, state.error), (None, None));
    let refused = peer.call::<Clean>(&asked).await?;
    assert_eq!(refused, Err(Refused::Said(NotCleaned::CannotClean)));
    drop(peer);
    daemon.signal_child(Signal::TERM)?;
    daemon.ended().await?;
    assert!(home.agent_session().join("scratchpad/notes.md").exists());
    assert!(home.history()?.is_empty());
    Ok(())
}

/// What is left does not go away because nothing can be removed now.
#[tokio::test]
async fn what_is_left_shows_also_where_nothing_can_be_removed() -> Result<()> {
    let home = Home::new()?;
    home.fill_agent_session()?;
    let (daemon, mut peer) = home.start().await?;
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    home.going().await?;
    assert_eq!(peer.call::<Cancel>(&()).await?, Ok(true));
    let left = settled(&mut peer).await?.leftovers;
    assert_eq!(left.len(), 1);
    drop(peer);
    end(daemon).await?;
    let Some(mut daemon) = home.spawn_with("openat2:error=ENOSYS")? else {
        return Ok(());
    };
    let state = state_of(&mut home.peer().await?).await?;
    assert!(state.cannot_clean.is_some());
    assert_eq!(state.leftovers, left);
    daemon.0.kill()?;
    Ok(())
}

/// What cannot go back because something else is there by now waits, and that is no error.
#[tokio::test]
async fn what_waits_for_its_place_is_told_once() -> Result<()> {
    let home = Home::new()?;
    home.fill_agent_session()?;
    let (mut daemon, mut peer) = home.start().await?;
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    home.going().await?;
    daemon.0.kill()?;
    daemon.ended().await?;
    drop(peer);
    // As if it had died before anything was compared. Then somebody makes a new one.
    for entry in fs::read_dir(home.state().join("removals"))?.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|it| it == "gone") {
            fs::rename(&path, path.with_extension("held"))?;
        }
    }
    home.write("new", &home.agent_session().join("new.md"), 1)?;
    fs::remove_file(home.path("log"))?;
    let (daemon, mut peer) = home.start().await?;
    for _ in 0..3 {
        measured(&home, &mut peer).await?;
    }
    let state = state_of(&mut peer).await?;
    assert_eq!(state.leftovers.len(), 1);
    assert_eq!(state.leftovers[0].waits_for, WaitsFor::Place);
    drop(peer);
    end(daemon).await?;
    let log = fs::read_to_string(home.path("log"))?;
    let about = log.lines().filter(|it| it.contains(".held"));
    assert_eq!(about.count(), 1, "{log}");
    assert!(!log.contains("ERROR"), "{log}");
    Ok(())
}

/// Between the last look at something and the call that takes it away there is always time,
/// and nobody knows how much. Here it is a third of a second.
#[tokio::test]
async fn what_is_put_in_a_place_while_the_call_that_empties_it_is_held_up_stays() -> Result<()> {
    let home = Home::new()?;
    let fault = "renameat2,unlinkat:delay_enter=300000";
    let Some(mut daemon) = home.spawn_with(fault)? else {
        return Ok(());
    };
    let mut peer = home.peer().await?;
    let asked = measured(&home, &mut peer).await?;
    let (notes, new) = (
        home.agent_session().join("scratchpad/notes.md"),
        home.path("new"),
    );
    fs::write(&new, "mine")?;
    let calls = || fs::read_to_string(home.path("calls"));
    let before = calls()?.len();
    peer.call::<Clean>(&asked).await?.unwrap();
    // It is in the call, and has not begun with it.
    let started = Instant::now();
    let moved = |calls: &str| calls.contains("unlinkat(") || calls.contains("renameat2(");
    while !moved(&calls()?[before..]) {
        ensure!(started.elapsed() < PATIENCE, "nothing goes");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fs::rename(new, &notes)?;
    settled(&mut peer).await?;
    assert_eq!(fs::read_to_string(notes)?, "mine");
    daemon.0.kill()?;
    Ok(())
}

/// One of two names of a file has gone, and somebody writes into it before the daemon has
/// looked at it again. Here they have a tenth of a second for that.
#[tokio::test]
async fn another_name_of_a_file_that_is_written_while_the_first_one_goes_stays() -> Result<()> {
    written_between(true).await
}
/// The same with as many bytes as there were: only the time says it.
#[tokio::test]
async fn another_name_of_a_file_that_is_overwritten_while_the_first_one_goes_stays() -> Result<()> {
    written_between(false).await
}
async fn written_between(longer: bool) -> Result<()> {
    use std::{io::Write as _, os::unix::fs::MetadataExt as _};
    let home = Home::new()?;
    let folder = home.agent_session().join("scratchpad");
    let (one, other) = (folder.join("one"), folder.join("other"));
    fs::write(&one, "notes")?;
    fs::hard_link(&one, &other)?;
    let Some(mut daemon) = home.spawn_with("unlinkat:delay_exit=100000")? else {
        return Ok(());
    };
    let mut peer = home.peer().await?;
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    let started = Instant::now();
    // Whoever had it open before would hold the session in its place. What counts is the same:
    // somebody has it when it is deleted.
    let both = || {
        let removals = fs::read_dir(home.state().join("removals")).ok()?;
        let mut taken = removals.flatten().map(|it| it.path());
        let taken = taken.find(|it| it.extension().is_some_and(|it| it == "gone"))?;
        let names = ["one", "other"].map(|it| taken.join("scratchpad").join(it));
        let options = fs::File::options().append(longer).write(true).clone();
        let open = |it| options.open(it).ok();
        let file = names.iter().find_map(open)?;
        (file.metadata().ok()?.nlink() == 2).then_some(file)
    };
    let mut open = loop {
        if let Some(file) = both() {
            break file;
        }
        ensure!(started.elapsed() < PATIENCE, "nothing is taken out");
        tokio::time::sleep(Duration::from_millis(1)).await;
    };
    while open.metadata()?.nlink() > 1 {
        ensure!(started.elapsed() < PATIENCE, "nothing goes");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let (written, all) = match longer {
        true => (" and mine", "notes and mine"),
        false => ("mine!", "mine!"),
    };
    open.write_all(written.as_bytes())?;
    settled(&mut peer).await?;
    assert_eq!(open.metadata()?.nlink(), 1, "what was written is gone");
    let kept = [one, other].into_iter().find(|it| it.exists());
    assert_eq!(fs::read_to_string(kept.unwrap())?, all);
    daemon.0.kill()?;
    Ok(())
}

/// Without a record of what it was, nobody could say later whose it is. So it does not go.
#[tokio::test]
async fn nothing_is_taken_out_when_there_is_no_room_to_write_down_what_it_was() -> Result<()> {
    let home = Home::new()?;
    let Some(mut daemon) = home.spawn_with("symlinkat,symlink:error=ENOSPC")? else {
        return Ok(());
    };
    let mut peer = home.peer().await?;
    let asked = measured(&home, &mut peer).await?;
    peer.call::<Clean>(&asked).await?.unwrap();
    settled(&mut peer).await?;
    let run = peer.call::<History>(&()).await?.unwrap().remove(0);
    assert_eq!((run.removed, run.skipped), (0, 1), "{run:?}");
    assert!(home.agent_session().join("scratchpad/notes.md").exists());
    assert_eq!(fs::read_dir(home.state().join("removals"))?.count(), 0);
    daemon.0.kill()?;
    Ok(())
}

/// Whichever write to the disk it is that cannot be confirmed: a policy that was answered with
/// an error arms nothing, now and later.
#[tokio::test]
async fn a_policy_that_was_refused_is_not_found_armed_by_the_next_daemon() -> Result<()> {
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    let mut refused = 0;
    for number in 1..8 {
        let home = Home::new()?;
        let _systemd = home.systemd(Says::Job(Some("stop"))).await?;
        let (daemon, mut peer) = home.start().await?;
        measured(&home, &mut peer).await?;
        end(daemon).await?;
        let fault = format!("fsync:error=EIO:when={number}");
        let Some(mut daemon) = home.spawn_with(&fault)? else {
            return Ok(());
        };
        let mut peer = home.peer().await?;
        let answer = peer.call::<SetPolicy>(&armed).await?;
        daemon.0.kill()?;
        daemon.ended().await?;
        // A killed daemon leaves its lock only when it has gone.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (daemon, _peer) = home.start().await?;
        end(daemon).await?;
        let cleaned = !home.history()?.is_empty();
        assert!(answer.is_ok() || !cleaned, "{number}: {answer:?}");
        refused += usize::from(answer.is_err());
    }
    assert!(refused > 1, "{refused}");
    Ok(())
}

#[tokio::test]
async fn without_room_for_it_a_policy_switches_off_and_an_old_plan_is_not_taken() -> Result<()> {
    let home = Home::new()?;
    let (daemon, mut peer) = home.start().await?;
    let policy = |retention_days| Policy {
        retention_days,
        ..Policy::default()
    };
    let armed = Policy {
        shutdown_enabled: true,
        ..policy(20)
    };
    peer.call::<SetPolicy>(&armed).await?.unwrap();
    let old = measured(&home, &mut peer).await?;
    peer.call::<SetPolicy>(&policy(20)).await?.unwrap();
    peer.call::<SetPolicy>(&armed).await?.unwrap();
    let asked = peer.call::<Clean>(&old).await?;
    assert_eq!(asked, Err(Refused::Said(NotCleaned::PreviewChanged)));
    let old = CleanParams {
        revision: state_of(&mut peer).await?.inventory.unwrap(),
        ..old
    };
    end(daemon).await?;
    let history = home.history()?;
    let changed = Err(Refused::Said(NotCleaned::PreviewChanged));
    // There is no room for a policy with much in it.
    let daemon = home.spawn_short_of_space()?;
    let mut peer = home.peer().await?;
    let kept = PathBuf::from(format!("/{:0>100}", 1));
    let large = Policy {
        excluded_projects: vec![kept; 128],
        ..armed
    };
    let refused = peer.call::<SetPolicy>(&large).await?;
    assert!(
        matches!(refused, Err(Refused::Failed { .. })),
        "{refused:?}"
    );
    // What the end may do is off, now and for the next daemon, until somebody decides.
    let state = state_of(&mut peer).await?;
    assert_eq!((&state.policy, state.at_shutdown), (&policy(20), None));
    assert!(state.switched_off.is_some());
    end(daemon).await?;
    let (daemon, mut peer) = home.start().await?;
    let state = state_of(&mut peer).await?;
    assert_eq!((&state.policy, state.at_shutdown), (&policy(20), None));
    assert!(state.switched_off.is_some());
    end(daemon).await?;
    assert_eq!(home.history()?, history);
    // There is room for this one, and none for the inventory with its plan.
    let daemon = home.spawn_short_of_space()?;
    let mut peer = home.peer().await?;
    let saved = peer.call::<SetPolicy>(&policy(21)).await?;
    assert_eq!(saved, Ok(policy(21)));
    assert_eq!(state_of(&mut peer).await?.switched_off, None);
    assert_eq!(peer.call::<Clean>(&old).await?, changed);
    let shown = state_of(&mut peer).await?.inventory.unwrap();
    assert_ne!(shown, old.revision);
    let unsaved = CleanParams {
        revision: shown,
        ..old.clone()
    };
    assert_eq!(peer.call::<Clean>(&unsaved).await?, changed);
    end(daemon).await?;
    // The next daemon has room again. The old plan is still not one of this policy.
    let (daemon, mut peer) = home.start().await?;
    let state = state_of(&mut peer).await?;
    assert_eq!(state.policy, policy(21));
    assert_eq!(peer.call::<Clean>(&old).await?, changed);
    assert!(home.agent_session().exists());
    assert_eq!(peer.call::<History>(&()).await?, Ok(history));
    let planned = CleanParams {
        revision: state.inventory.unwrap(),
        ..old
    };
    peer.call::<Clean>(&planned).await?.unwrap();
    assert_eq!(settled(&mut peer).await?.error, None);
    assert!(!home.agent_session().exists());
    end(daemon).await
}

/// The most of everything that a scan lists, with paths of this length.
fn at_the_bounds(length: usize) -> Snapshot {
    let path = |number: usize| PathBuf::from(format!("/{number:0>0$}", length - 1));
    let candidate = |number: usize| Candidate {
        bytes: u64::MAX,
        newest: u64::MAX,
        fingerprint: u64::MAX,
        protected: true,
        activity_blocked: true,
        units: (number % 3 == 2).then_some(100_000),
        reason: Reason::Held(Held::NotMeasured("x".repeat(40))),
        ..Candidate::of(
            path(number),
            path(number),
            [
                Kind::CargoRegistry,
                Kind::AgentScratch,
                Kind::CargoIncremental,
            ][number % 3],
        )
    };
    let usage = |number| Usage {
        path: path(number),
        category: Category::ManagedElsewhere,
        bytes: u64::MAX,
        partial: true,
        unreadable: usize::MAX,
        measured_at: u64::MAX,
    };
    Snapshot {
        revision: format!("{}-{}", u128::from(u64::MAX), u32::MAX),
        scanned_at: u64::MAX,
        usage: (0..4096).map(usage).collect(),
        candidates: (0..3 * 4096).map(candidate).collect(),
        errors: vec!["x".repeat(length + 100); 64],
        observation_notes: vec!["x".repeat(length + 100); 16],
        ..Snapshot::default()
    }
}

#[tokio::test]
async fn an_inventory_with_the_most_of_everything_arrives() -> Result<()> {
    let home = Home::new()?;
    // Longer than any path of a cache in a real home folder: about 300 letters, twice.
    let most = at_the_bounds(300);
    home.keep("snapshot.json", &most)?;
    let (daemon, mut peer) = home.start().await?;
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert!(inventory == Some(most.inventory()), "another inventory");
    end(daemon).await
}

#[tokio::test]
async fn an_inventory_that_is_too_large_is_an_error_and_the_last_one_stays() -> Result<()> {
    let mut home = Home::new()?;
    let (daemon, mut peer) = home.start().await?;
    let before = measured(&home, &mut peer).await?;
    end(daemon).await?;
    // Fewer agent sessions than are listed, each with a path as long as paths can be.
    let uid = rustix::process::getuid().as_raw();
    let mut root = home.path("long");
    while root.as_os_str().len() < 3600 {
        root.push("x".repeat(250));
    }
    root.push(format!("claude-{uid}"));
    let project = root.join("-p");
    fs::create_dir_all(&project)?;
    let enough = 16 * 1024 * 1024 / (2 * project.as_os_str().len());
    assert!(enough < 4096);
    for number in 0..enough {
        let session = format!("{number:08x}-1111-4222-8333-944455556666");
        fs::create_dir(project.join(session))?;
    }
    home.config.agent_scratch = Some(root);
    home.configure()?;
    let (daemon, mut peer) = home.start().await?;
    peer.call::<Scan>(&()).await?.unwrap();
    // Every one is looked for among all processes of this machine, which takes a while.
    let state = settled_within(&mut peer, 6 * PATIENCE).await?;
    let error = state.error.context("it was kept")?;
    assert!(error.contains("exceeds limit"), "{error}");
    // Everything else goes on, with what was known before.
    assert_eq!(state.inventory, Some(before.revision));
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert_eq!(inventory.context("no inventory")?.candidates.len(), 21);
    end(daemon).await
}

/// As much as a file of the state may hold, which is the most that an answer can be.
const MOST: usize = 15 * 1024 * 1024;

fn large(bytes: usize) -> Snapshot {
    let row = |number: usize| PathBuf::from(format!("/{number:0>4000}"));
    let candidate = |number| Candidate {
        reason: Reason::Warm,
        ..Candidate::of(row(number), row(number), Kind::Node)
    };
    let usage = |number| Usage {
        path: row(number),
        category: Category::Shared,
        bytes: u64::MAX,
        partial: true,
        unreadable: usize::MAX,
        measured_at: u64::MAX,
    };
    let rows = bytes / 2 / 4000;
    Snapshot {
        revision: "large".into(),
        complete: true,
        usage: (0..rows).map(usage).collect(),
        candidates: (0..rows / 2).map(candidate).collect(),
        ..Snapshot::default()
    }
}

#[tokio::test]
async fn the_largest_answers_arrive_and_who_does_not_read_them_holds_nobody_up() -> Result<()> {
    let home = Home::alone()?;
    let large = large(MOST);
    home.keep("snapshot.json", &large)?;
    let left = vec![PathBuf::from(format!("/{:0>4000}", 1)); 70];
    let runs: Vec<Run> = (0..50)
        .map(|number| Run {
            details: vec!["x".repeat(200); 64],
            partial: left.clone(),
            ..Run::begun(number.to_string(), Trigger::Pressure, number)
        })
        .collect();
    home.keep("history.json", &runs)?;
    let (daemon, mut peer) = home.start().await?;
    let started = Instant::now();
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert!(inventory == Some(large.inventory()), "another inventory");
    // How long that takes on this machine, whatever else it does.
    let alone = started.elapsed();
    assert!(
        peer.call::<History>(&()).await? == Ok(runs),
        "another history"
    );
    let mut hanging = home.peer().await?;
    hanging.hang();
    for _ in 0..4 {
        hanging.ask::<Inventory>(&()).await?;
    }
    let started = Instant::now();
    for _ in 0..20 {
        state_of(&mut peer).await?;
    }
    let inventory = peer.call::<Inventory>(&()).await?.unwrap();
    assert!(inventory == Some(large.inventory()), "another inventory");
    // Nobody waits for the five seconds that the daemon gives a frame.
    let beside = started.elapsed();
    let most = 2 * alone + Duration::from_secs(4);
    assert!(beside < most, "{beside:?}, and {alone:?} alone");
    end(daemon).await
}

#[tokio::test]
async fn a_daemon_that_goes_away_ends_its_work_and_answers_what_it_was_asked() -> Result<()> {
    let home = Home::new()?;
    // More than the socket takes at once, and not so much that a busy machine needs the
    // three seconds for it that the daemon has to come to its end.
    let large = large(MOST / 8);
    home.keep("snapshot.json", &large)?;
    let (mut daemon, mut peer) = home.start().await?;
    home.hold()?;
    peer.call::<Scan>(&()).await?.unwrap();
    home.held().await?;
    let mut asked = peer.ask::<Inventory>(&()).await?;
    // What was asked first has been read when the second has an answer.
    assert!(state_of(&mut peer).await?.work.is_some());
    daemon.signal(Signal::TERM);
    let inventory = asked.answer().await?.unwrap();
    assert!(inventory == Some(large.inventory()), "another inventory");
    // Nothing new is begun, whether it still says so or has gone.
    if let Ok(answer) = peer.call::<Scan>(&()).await {
        let stopping = Refused::NotDone(NotDone::Stopping);
        let expected = [Err(stopping), Err(Refused::Said(Busy::Running))];
        assert!(expected.contains(&answer), "{answer:?}");
    }
    home.release()?;
    assert!(daemon.ended().await?.success());
    assert!(!home.socket().exists());
    // As much as was measured is kept, and it says that it is not everything.
    let kept = home.snapshot()?;
    assert!(!kept.complete && kept.revision != "large");
    assert!(home.history()?.is_empty());
    Ok(())
}

/// A daemon that is switched on for the end of the session, with something to look at then.
async fn armed(home: &Home) -> Result<Process> {
    let (daemon, mut peer) = home.start().await?;
    measured(home, &mut peer).await?;
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    assert_eq!(peer.call::<SetPolicy>(&armed).await?, Ok(armed));
    Ok(daemon)
}

#[tokio::test]
async fn a_daemon_that_is_stopped_while_the_session_goes_on_does_not_clean() -> Result<()> {
    // A person stops the unit, or starts it anew; somebody starts the session's own target
    // anew; it is not known, or it is not said in time.
    let home = Home::new()?;
    for says in [
        Says::Job(None),
        Says::Job(Some("restart")),
        Says::Job(Some("start")),
        Says::Job(Some("")),
        Says::Unknown,
        Says::Nothing,
    ] {
        let _systemd = home.systemd(says).await?;
        end(armed(&home).await?).await?;
        assert_eq!(home.history()?, [], "{says:?}");
    }
    // The same daemon does it at the end. Without a bus nobody can say so.
    let systemd = home.systemd(Says::Job(Some("stop"))).await?;
    end(armed(&home).await?).await?;
    assert_eq!(home.history()?.len(), 1);
    drop(systemd);
    end(armed(&home).await?).await?;
    fs::remove_file(home.bus())?;
    end(armed(&home).await?).await?;
    assert_eq!(home.history()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn the_end_of_the_session_cleans_when_it_is_switched_on_and_not_otherwise() -> Result<()> {
    let home = Home::new()?;
    let _systemd = home.systemd(Says::Job(Some("stop"))).await?;
    let (daemon, mut peer) = home.start().await?;
    peer.call::<Scan>(&()).await?.unwrap();
    settled(&mut peer).await?;
    end(daemon).await?;
    assert!(home.history()?.is_empty());
    // Measured long ago, as far as anybody can tell. It is looked at again, and was used
    // just now.
    let mut snapshot = home.snapshot()?;
    for candidate in &mut snapshot.candidates {
        candidate.newest = 1;
    }
    home.keep("snapshot.json", &snapshot)?;
    let (daemon, mut peer) = home.start().await?;
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    assert_eq!(peer.call::<SetPolicy>(&armed).await?, Ok(armed));
    let selection = state_of(&mut peer).await?.at_shutdown;
    assert_eq!(selection.map(|it| it.candidates), Some(20));
    let begun = now();
    end(daemon).await?;
    let history = home.history()?;
    assert_eq!(history.len(), 1);
    let run = &history[0];
    assert_eq!(
        (run.trigger, run.removed, run.skipped),
        (Trigger::Shutdown, 0, 20)
    );
    assert!(run.started_at >= begun && run.error.is_none(), "{run:?}");
    assert!(home.agent_session().exists());
    Ok(())
}

#[tokio::test]
async fn a_second_daemon_ends_without_touching_anything() -> Result<()> {
    let home = Home::new()?;
    let (daemon, mut peer) = home.start().await?;
    let log = || fs::read_to_string(home.path("log"));
    // The same session, and then another one of the same person.
    assert!(!home.spawn()?.ended().await?.success());
    let before = log()?;
    fs::create_dir(home.path("other"))?;
    fs::set_permissions(home.path("other"), fs::Permissions::from_mode(0o700))?;
    let output = home
        .command(None)
        .env("XDG_RUNTIME_DIR", home.path("other"))
        .output()?;
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success());
    assert!(said.contains("Another storage daemon has"), "{said}");
    assert_eq!(log()?, before);
    assert_eq!(state_of(&mut peer).await?.work, None);
    assert!(home.peer().await.is_ok());
    end(daemon).await
}

#[tokio::test]
async fn a_signal_during_the_start_is_kept_until_the_daemon_can_end_as_usual() -> Result<()> {
    let home = Home::new()?;
    let config = home.path("config.json");
    fs::remove_file(&config)?;
    let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    let fifo = rustix::fs::FileType::Fifo;
    rustix::fs::mknodat(rustix::fs::CWD, &config, fifo, mode, 0)?;
    let mut daemon = home.spawn()?;
    // It opens when the daemon reads it, and the signals were registered before.
    let opened = tokio::task::spawn_blocking(move || fs::File::options().write(true).open(config));
    let mut written = tokio::time::timeout(PATIENCE, opened).await???;
    daemon.signal(Signal::TERM);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(daemon.0.try_wait()?.is_none());
    written.write_all(&home.configuration()?)?;
    drop(written);
    assert!(daemon.ended().await?.success());
    let log = fs::read_to_string(home.path("log"))?;
    assert!(log.contains("storage-daemon started"), "{log}");
    Ok(())
}

#[tokio::test]
async fn the_command_asks_the_daemon_and_prints_words() -> Result<()> {
    let home = Home::new()?;
    // Without a daemon it says so, and measures nothing by itself.
    let alone = home.run("scan")?;
    assert!(!alone.status.success() && alone.stdout.is_empty());
    assert!(!home.state().exists());
    let daemon = home.spawn()?;
    let mut peer = home.peer().await?;
    let output = home.run("scan")?;
    let printed = String::from_utf8(output.stdout)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for expected in [
        " available of ",
        "Where it is:",
        "(projects)",
        "(not measured)",
        "A cleanup would take 0.0 KiB of 0 caches:",
    ] {
        assert!(printed.contains(expected), "{expected}: {printed}");
    }
    assert!(!printed.contains('{'), "{printed}");
    assert!(state_of(&mut peer).await?.inventory.is_some());
    // What there is no longer, and never was. None of them begins a second daemon.
    for word in ["tend", "inventory", "shutdown", "client", "purge"] {
        let output = home.run(word)?;
        assert!(!output.status.success(), "{word}");
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(said.contains("Usage: storage-daemon"), "{said}");
    }
    assert!(home.run("help")?.status.success());
    end(daemon).await
}
