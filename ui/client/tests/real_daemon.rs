//! The client against the real app daemon, in a session made for the test: a temporary
//! folder, a bus of its own and a compositor that the test plays. Nothing of the desktop
//! is reachable from there.
//!
//! The daemon cannot be built in the same Cargo call as this crate (see "Never build
//! both together" in `ui/README.md`), so the test is told where it is:
//!
//! ```text
//! nix develop -c cargo build --locked -p app-daemon
//! SHE3LIST_APP_DAEMON=$PWD/target/debug/app-daemon \
//!     ./dev cargo test --locked -p client --test real_daemon -- --nocapture
//! ```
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

use app_api::events::{Data, Event};
use app_api::methods::{OperationStatus, Refresh, Revision};
use app_api::model::ApplicationPage;
use app_api::params::{OperationStatusParams, QueryParams};
use app_api::replies::ErrorCode;
use app_api::{AppDaemon, SOCKET, stream};
use client::{Client, Error, Limits, NotSent, Options, Presence, Subscription, Update, Why};
use futures_lite::future::{block_on, or};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::json;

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
        self.root.path().join(format!("run/{SOCKET}.sock"))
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

fn refresh(client: &Client<AppDaemon>) -> ApplicationPage {
    let params = QueryParams {
        query: String::new(),
        category: String::new(),
        generation: 1,
        limit: 10,
    };
    wait("a refresh", client.call::<Refresh>(&params, PATIENCE)).unwrap()
}

fn names(page: &ApplicationPage) -> Vec<&str> {
    let ids = page.applications.iter().map(|it| it.identity.id.as_str());
    let mut ids: Vec<_> = ids.collect();
    ids.sort_unstable();
    ids
}

fn until(
    what: &str,
    changes: &mut Subscription<Event<'static>>,
    wanted: impl Fn(&Update<Event<'static>>) -> bool,
) {
    wait(what, async {
        loop {
            let update = changes.next().await.expect("the client has stopped");
            if wanted(&update) {
                return;
            }
        }
    });
}

#[test]
fn the_real_daemon_comes_goes_and_comes_back() {
    let Some(program) = std::env::var_os(DAEMON) else {
        println!("skipped: {DAEMON} does not say where the daemon is");
        return;
    };
    let program = fs::canonicalize(program).expect(DAEMON);
    let session = Session::new(program);
    session.install("first");

    // The shell is there before the daemon.
    // Its daemons live for seconds only, and the pauses would grow with each.
    let limits = Limits {
        longest_pause: 500,
        ..Limits::default()
    };
    let (client, work) = Client::new(Options::new(AppDaemon, session.socket()).limits(limits));
    std::thread::spawn(move || block_on(work));
    let mut changes = client.subscribe(&[stream::APPLICATIONS, stream::OPERATION], Event::parse);
    let away = |why| move |it: &Update<_>| matches!(it, Update::Away(it) if *it == why);
    let began = |it: &Update<_>| *it == Update::Began;
    until("no daemon", &mut changes, away(Why::NotRunning));

    let mut daemon = session.daemon();
    until("the first start", &mut changes, began);
    assert_eq!(client.presence(), Presence::Here);
    assert_eq!(names(&refresh(&client)), ["first.desktop"]);

    // More at once than the daemon takes from one connection.
    let asked: Vec<_> = (0..40)
        .map(|_| client.call::<Revision>(&json!({}), PATIENCE))
        .collect();
    for asked in asked {
        wait("a revision", asked).unwrap();
    }

    let nothing = OperationStatusParams {
        operation_id: "nothing".into(),
    };
    let refused = client.call::<OperationStatus>(&nothing, PATIENCE);
    let Err(Error::Refused(error)) = wait("a refusal", refused) else {
        panic!("not refused");
    };
    assert_eq!(
        ErrorCode::parse(&error.code),
        Some(ErrorCode::RequestNotFound)
    );

    // The event comes, and what it is about can be read.
    session.install("second");
    let page = refresh(&client);
    assert_eq!(names(&page), ["first.desktop", "second.desktop"]);
    until(
        "a change",
        &mut changes,
        |it| matches!(it, Update::Event(event) if matches!(event.data, Data::Changed(_))),
    );

    for round in 0..2 {
        if round == 0 {
            // A crash: the socket's file stays behind.
            daemon.0.kill().unwrap();
        } else {
            let pid = Pid::from_child(&daemon.0);
            kill_process(pid, Signal::TERM).unwrap();
        }
        until("the end", &mut changes, away(Why::NotRunning));
        daemon.0.wait().unwrap();
        assert_eq!(
            wait(
                "a request without a daemon",
                client.call::<Revision>(&json!({}), PATIENCE)
            ),
            Err(Error::NotSent(NotSent::Away(Why::NotRunning)))
        );
        daemon = session.daemon();
        until("the next start", &mut changes, began);
        let page = refresh(&client);
        assert_eq!(names(&page), ["first.desktop", "second.desktop"]);
    }
    println!("the real daemon was started three times");
}
