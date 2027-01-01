//! The client against the real app daemon, in a session made for the test: a temporary
//! folder, a bus of its own and a compositor that the test plays. Nothing of the desktop
//! is reachable from there.
//!
//! The daemon cannot be built in the same Cargo call as this crate (see "Never build
//! both together" in `ui/README.md`), so the test is told where it is:
//!
//! ```text
//! nix develop -c cargo build --locked --profile store -p app-daemon
//! SHE3LIST_APP_DAEMON=$PWD/target/store/app-daemon \
//!     ./dev cargo test --locked -p client --test real_daemon -- --nocapture
//! ```
//!
//! Both have to be made from the same files, or they are two builds and do not speak with
//! each other.
//!
//! What the daemon needs is written down in its own tests,
//! `daemons/app/tests/support/mod.rs`.

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use app_api::AppDaemon;
use app_api::applications::{
    Changed, Execute, Operation, OperationStatus, Refresh, Revision, UpdateSettings,
};
use app_api::model::{ApplicationPage, OperationStatus as Status};
use app_api::params::{
    ApplicationAction, ExecuteParams, OperationParams, QueryParams, UpdateSettingsParams,
};
use app_api::refusals::NoOperation;
use client::api::{Daemon, Watch};
use client::socket::{Fingerprint, Mismatch, Opening, Refused};
use client::{AskError, FrameClient, Limits, NotSent, Presence, Subscription, Update, Why};
use futures_lite::future::{block_on, or};
use rustix::process::{Pid, Signal, kill_process};

const DAEMON: &str = "SHE3LIST_APP_DAEMON";
const PATIENCE: Duration = Duration::from_secs(20);

/// Killed with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A session with nothing in it.
struct Session {
    program: PathBuf,
    address: String,
    _bus: Process,
    // The last to go.
    root: tempfile::TempDir,
}

impl Session {
    fn new(program: PathBuf) -> Self {
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let root = tempfile::Builder::new().prefix("cl-").tempdir_in("/tmp");
        let root = root.unwrap();
        for folder in [
            "bin",
            "data/applications",
            "config",
            "state",
            "cache",
            "empty",
            "run/hypr/fixture",
        ] {
            fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        let run = root.path().join("run");
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        takes_every_launch(&root.path().join("bin/uwsm-app"));
        play_compositor(&run.join("hypr/fixture"));
        let (bus, address) = private_bus(root.path());
        Self {
            program,
            address,
            _bus: bus,
            root,
        }
    }

    fn socket(&self) -> PathBuf {
        self.root
            .path()
            .join(format!("run/{}.sock", AppDaemon::SOCKET))
    }

    fn install(&self, name: &str) {
        let entry = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n");
        let folder = self.root.path().join("data/applications");
        fs::write(folder.join(format!("{name}.desktop")), entry).unwrap();
    }

    fn daemon(&self) -> Process {
        let root = self.root.path();
        let mut command = Command::new(&self.program);
        command
            .arg("daemon")
            .env_clear()
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.address)
            .env("HOME", root)
            .env("PATH", root.join("bin"))
            .env("XDG_DATA_DIRS", root.join("empty"))
            .env("APP_DAEMON_UPDATE_WORKER", "/nonexistent/update-worker")
            .env("HYPRLAND_INSTANCE_SIGNATURE", "fixture")
            .env("SHELLLIST_TEMPORARY_WORKSPACES", "0")
            .env("RUST_LOG", "error")
            .env("TOKIO_WORKER_THREADS", "2")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        for (variable, folder) in [
            ("XDG_DATA_HOME", "data"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_RUNTIME_DIR", "run"),
        ] {
            command.env(variable, root.join(folder));
        }
        Process(command.spawn().unwrap())
    }
}

/// A program that starts what it is told to, as far as the daemon can see.
fn takes_every_launch(path: &Path) {
    let folders = std::env::var_os("PATH").unwrap();
    let shell = std::env::split_paths(&folders).map(|it| it.join("sh"));
    let shell = shell.into_iter().find(|it| it.is_file()).expect("a shell");
    fs::write(path, format!("#!{}\nexit 0\n", shell.display())).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// Without service folders, so that nothing can be started through it.
fn private_bus(root: &Path) -> (Process, String) {
    let config = root.join("bus.conf");
    let text = format!(
        "<busconfig><type>session</type><listen>unix:tmpdir={}</listen>\
         <auth>EXTERNAL</auth><policy context=\"default\"><allow user=\"*\"/>\
         <allow own=\"*\"/><allow send_destination=\"*\"/>\
         <allow receive_sender=\"*\"/></policy></busconfig>",
        root.join("run").display()
    );
    fs::write(&config, text).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", config.display()))
        .args(["--nofork", "--print-address=1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon, which the development shell has");
    let output = bus.stdout.take().unwrap();
    let bus = Process(bus);
    let mut address = String::new();
    BufReader::new(output).read_line(&mut address).unwrap();
    (bus, address.trim().into())
}

/// Answers what the daemon asks Hyprland, and has no windows.
fn play_compositor(folder: &Path) {
    let commands = UnixListener::bind(folder.join(".socket.sock")).unwrap();
    std::thread::spawn(move || {
        for mut stream in commands.incoming().flatten() {
            let mut request = String::new();
            if stream.read_to_string(&mut request).is_err() {
                continue;
            }
            let answer = match request.as_str() {
                "j/status" => r#"{"configProvider":"lua"}"#,
                "j/version" => r#"{"version":"0.57.1"}"#,
                "j/activeworkspace" => r#"{"id":1,"name":"1","address":"1","type":"normal"}"#,
                "j/clients" => "[]",
                _ => "ok",
            };
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    let events = UnixListener::bind(folder.join(".socket2.sock")).unwrap();
    // Held open: the daemon ends when they close.
    std::thread::spawn(move || {
        let mut held = Vec::new();
        while let Ok((stream, _)) = events.accept() {
            held.push(stream);
        }
    });
}

fn wait<T>(what: &str, work: impl Future<Output = T>) -> T {
    let found = block_on(or(async { Some(work.await) }, async {
        async_io::Timer::after(PATIENCE).await;
        None
    }));
    found.unwrap_or_else(|| panic!("waited in vain: {what}"))
}

type Updates<W> = Subscription<<W as Watch>::State, AskError<<W as Watch>::Refused>>;
type Heard<W> = Update<<W as Watch>::State, AskError<<W as Watch>::Refused>>;

fn start<D: Daemon>(daemon: D, socket: &Path, limits: Limits) -> FrameClient<D> {
    let (client, work) = FrameClient::new(daemon, socket, limits);
    std::thread::spawn(move || block_on(work));
    client
}

/// The daemons of the test live for seconds only, and the pauses would grow with each.
fn impatient() -> Limits {
    Limits {
        longest_pause: 500,
        ..Limits::default()
    }
}

fn refresh(client: &FrameClient<AppDaemon>) -> ApplicationPage {
    let asked = client.call::<Refresh>(&QueryParams::default(), PATIENCE);
    wait("a refresh", asked).unwrap()
}

fn names(page: &ApplicationPage) -> Vec<&str> {
    let ids = page.applications.iter().map(|it| it.identity.id.as_str());
    let mut ids: Vec<_> = ids.collect();
    ids.sort_unstable();
    ids
}

/// The first of what comes that `wanted` makes something of.
fn until<W: Watch, T>(
    what: &str,
    updates: &mut Updates<W>,
    wanted: impl Fn(Heard<W>) -> Option<T>,
) -> T {
    wait(what, async {
        loop {
            let update = updates.next().await.expect("the client has stopped");
            if let Some(found) = wanted(update) {
                return found;
            }
        }
    })
}

/// After the daemon has come, the state is there without a question.
fn began(what: &str, changes: &mut Updates<Changed>) -> u64 {
    until::<Changed, _>(what, changes, |it| {
        matches!(it, Update::Began).then_some(())
    });
    match wait(what, changes.next()) {
        Some(Update::Event(state)) => state,
        other => panic!("{other:?}"),
    }
}

fn away(what: &str, changes: &mut Updates<Changed>, why: &Why) {
    until::<Changed, _>(what, changes, |it| {
        matches!(it, Update::Away(it) if it == *why).then_some(())
    });
}

fn program() -> Option<PathBuf> {
    let Some(program) = std::env::var_os(DAEMON) else {
        println!("skipped: {DAEMON} does not say where the daemon is");
        return None;
    };
    Some(fs::canonicalize(program).expect(DAEMON))
}

#[test]
fn the_real_daemon_comes_goes_and_comes_back() {
    let Some(program) = program() else { return };
    let session = Session::new(program);
    session.install("first");

    // The shell is there before the daemon.
    let client = start(AppDaemon, &session.socket(), impatient());
    let mut changes = client.watch::<Changed>(&());
    away("no daemon", &mut changes, &Why::NotRunning);

    let mut daemon = session.daemon();
    let before = began("the first start", &mut changes);
    assert_eq!(client.presence(), Presence::Here);
    assert_eq!(names(&refresh(&client)), ["first.desktop"]);

    // More at once than the daemon takes from one connection.
    let asked: Vec<_> = (0..40)
        .map(|_| client.call::<Revision>(&(), PATIENCE))
        .collect();
    for asked in asked {
        wait("a revision", asked).unwrap();
    }

    let nothing = OperationParams {
        operation_id: "nothing".into(),
    };
    let refused = client.call::<OperationStatus>(&nothing, PATIENCE);
    assert_eq!(
        wait("a refusal", refused),
        Err(AskError::Refused(Refused::Said(NoOperation::NotKnown)))
    );

    // A change comes, and what it is about can be read.
    session.install("second");
    let page = refresh(&client);
    assert_eq!(names(&page), ["first.desktop", "second.desktop"]);
    until::<Changed, _>("a change", &mut changes, |it| {
        matches!(it, Update::Event(now) if now != before).then_some(())
    });

    for round in 0..2 {
        if round == 0 {
            // A crash: the socket's file stays behind.
            daemon.0.kill().unwrap();
        } else {
            let pid = Pid::from_child(&daemon.0);
            kill_process(pid, Signal::TERM).unwrap();
        }
        away("the end", &mut changes, &Why::NotRunning);
        daemon.0.wait().unwrap();
        let asked = client.call::<Revision>(&(), PATIENCE);
        assert_eq!(
            wait("a request without a daemon", asked),
            Err(AskError::NotSent(NotSent::Away(Why::NotRunning)))
        );
        daemon = session.daemon();
        began("the next start", &mut changes);
        let page = refresh(&client);
        assert_eq!(names(&page), ["first.desktop", "second.desktop"]);
    }
    println!("the real daemon was started three times");
}

#[test]
fn a_reader_that_is_too_slow_for_the_real_daemon_gets_the_whole_state() {
    const CHANGES: usize = 12;
    let Some(program) = program() else { return };
    let session = Session::new(program);
    session.install("first");
    let _daemon = session.daemon();
    let limits = Limits {
        events: 4,
        ..impatient()
    };
    let client = start(AppDaemon, &session.socket(), limits);
    let mut quick = client.watch::<Changed>(&());
    let mut last = began("the start", &mut quick);
    // Nobody reads this one for a while.
    let mut slow = client.watch::<Changed>(&());
    for number in 0..CHANGES {
        let params = UpdateSettingsParams {
            target_id: "first.desktop".into(),
            category: Some(Some(["code", "media"][number % 2].into())),
            ..UpdateSettingsParams::default()
        };
        wait(
            "a preference",
            client.call::<UpdateSettings>(&params, PATIENCE),
        )
        .unwrap();
        let before = last;
        last = until::<Changed, _>("a change", &mut quick, |it| match it {
            Update::Event(now) if now != before => Some(now),
            Update::Away(why) => panic!("{why}"),
            _ => None,
        });
    }
    // What `quick` has heard last may be a change of the start, and the last one still come.
    let now = began("how things are", &mut client.watch::<Changed>(&()));
    let missed = until::<Changed, _>("the gap", &mut slow, |it| match it {
        Update::Missed(missed) => Some(missed),
        _ => None,
    });
    assert!(missed > 0);
    // By itself.
    until::<Changed, _>("the whole state", &mut slow, |it| match it {
        Update::Event(state) => (state == now).then_some(()),
        other => panic!("{other:?}"),
    });
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn a_launch_by_the_real_daemon_is_followed_to_its_end() {
    let Some(program) = program() else { return };
    let session = Session::new(program);
    session.install("first");
    let _daemon = session.daemon();
    let client = start(AppDaemon, &session.socket(), impatient());
    began("the start", &mut client.watch::<Changed>(&()));
    refresh(&client);

    let params = ExecuteParams::of("first.desktop", ApplicationAction::Launch);
    let (asked, mut rest) = client.call_then::<Execute>(&params, PATIENCE);
    let accepted = wait("the answer", asked).unwrap();
    let mut told = Vec::new();
    while let Some(update) = wait("what becomes of it", rest.next()) {
        match update {
            Update::Began => {}
            Update::Event(now) => {
                assert_eq!(now.id, accepted.id);
                told.push(now);
            }
            other => panic!("{other:?}"),
        }
    }
    let last = told.last().expect("at least how it is at first");
    assert_eq!(last.status, Status::Completed, "{told:?}");

    // It is over, and can still be looked at.
    let mut again = client.watch::<Operation>(&accepted.id);
    let state = until::<Operation, _>("the state after the end", &mut again, |it| match it {
        Update::Event(state) => Some(state),
        _ => None,
    });
    assert_eq!(state, *last);
    assert_eq!(wait("the end", again.next()), None);
}

/// The daemon that a shell of another build believes to find.
#[derive(Debug, Clone, Copy)]
struct Older;

impl Daemon for Older {
    const OPENING: Opening = Opening {
        fingerprint: Fingerprint::from_bytes([1; 32]),
        ..AppDaemon::OPENING
    };
    const SOCKET: &'static str = AppDaemon::SOCKET;
}

#[test]
fn a_shell_of_another_build_is_told_so_and_the_right_one_is_served() {
    let Some(program) = program() else { return };
    let session = Session::new(program);
    let _daemon = session.daemon();
    let client = start(AppDaemon, &session.socket(), impatient());
    began("the start", &mut client.watch::<Changed>(&()));

    let older = start(Older, &session.socket(), impatient());
    let mismatch = Presence::Away(Why::Mismatch(Mismatch::OtherBuild));
    let mut presences = older.presences();
    wait("the mismatch", async {
        while presences.next().await.as_ref() != Some(&mismatch) {}
    });
    // It stays so, and the daemon is not asked again and again.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(older.presence(), mismatch);
    wait("a revision", client.call::<Revision>(&(), PATIENCE)).unwrap();
}
