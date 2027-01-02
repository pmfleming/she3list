//! `debug logs` as a program: without a daemon, and with one that comes and goes.
use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::{fs::PermissionsExt as _, net::UnixListener, process::ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nm_api::{
    NmDaemon, operations,
    params::{LogLevel, LogsParams, OperationParams},
    refusals::{NoLogs, NoOperation},
    replies::{LogPage, LogRecord, RequestStatus},
};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Fingerprint, Never, NotDone, OPENING_BYTES, Opening, Refused},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, FrameListener};
use tokio::sync::Notify;

fn folder() -> tempfile::TempDir {
    let private = std::fs::Permissions::from_mode(0o700);
    let mut folder = tempfile::Builder::new();
    folder.permissions(private).tempdir().unwrap()
}

#[test]
fn without_a_daemon_there_is_no_log_and_the_command_says_so() {
    let folder = folder();
    // A database that a daemon left is not opened.
    let state = folder.path().join("state/nm-daemon");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("logs-turso-v1.db"), "left behind").unwrap();
    for follow in [&[][..], &["--follow"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_nm-daemon"))
            .args(["debug", "logs"])
            .args(follow)
            .env_clear()
            .env("XDG_RUNTIME_DIR", folder.path())
            .env("XDG_STATE_HOME", folder.path().join("state"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "nm-daemon is not running. It alone can read its log, so there is nothing to show \
             until it is started.\n"
        );
    }
}

const WAITING: &str = "nm-daemon has stopped. Waiting for it to start again.\n";

fn follow(folder: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_nm-daemon"))
        .args(["debug", "logs", "--follow", "--grep", "it"])
        .env_clear()
        .env("XDG_RUNTIME_DIR", folder)
        .env("XDG_STATE_HOME", folder.join("state"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

type Said = Answer<LogPage, NoLogs>;

/// A daemon that gives these answers, each to a question with this `after`, and then stops.
struct Played {
    script: Mutex<VecDeque<(Option<i64>, Said)>>,
    wrong: Mutex<Vec<LogsParams>>,
    over: Notify,
}

shelllist_daemon_tokio::serve_tables! {
    service: Played;
    daemon: NmDaemon;
    tables: [nm_api::operations];
}

impl operations::Handler for Played {
    type Caller = Asker;

    async fn operation_status(&self, _: OperationParams, _: Asker) -> Answer<RequestStatus, Never> {
        Err(Refused::NotDone(NotDone::NotServed))
    }

    async fn operation_cancel(&self, _: OperationParams, _: Asker) -> Answer<(), NoOperation> {
        Err(Refused::NotDone(NotDone::NotServed))
    }

    async fn daemon_logs(&self, asked: LogsParams, _: Asker) -> Said {
        let mut script = self.script.lock().unwrap();
        let Some((after, said)) = script.pop_front() else {
            // It is ending.
            return Err(Refused::NotDone(NotDone::Stopping));
        };
        if script.is_empty() {
            self.over.notify_one();
        }
        if (asked.after, asked.contains.as_deref()) != (after, Some("it")) {
            self.wrong.lock().unwrap().push(asked);
        }
        said
    }
}

/// Plays a daemon until it has given these answers.
fn answer(folder: &Path, answers: impl IntoIterator<Item = (Option<i64>, Said)>) {
    let played = Arc::new(Played {
        script: Mutex::new(answers.into_iter().collect()),
        wrong: Mutex::default(),
        over: Notify::new(),
    });
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let listener = FrameListener::bind(folder, NmDaemon::SOCKET).await.unwrap();
        let stop = Arc::clone(&played);
        let stop = async move { stop.over.notified().await };
        let served = listener.serve(Arc::clone(&played), FrameLimits::default(), stop);
        let served = tokio::time::timeout(Duration::from_secs(30), served).await;
        served.expect("the command does not ask").unwrap();
    });
    assert!(played.script.lock().unwrap().is_empty());
    assert_eq!(*played.wrong.lock().unwrap(), []);
}

/// Takes one connection, says `this` and hangs up.
fn hang_up(folder: &Path, this: &[u8]) {
    let socket = folder.join(format!("{}.sock", NmDaemon::SOCKET));
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => panic!("the command does not connect: {error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.write_all(this).unwrap();
    // Until the command has said who it is: bytes that nobody read would break the connection.
    let _ = stream.read_exact(&mut [0; OPENING_BYTES]);
    drop(stream);
    std::fs::remove_file(socket).unwrap();
}

fn page(records: &[i64], newest: i64) -> Said {
    let records = records.iter().map(|&id| LogRecord {
        id,
        timestamp_ms: id,
        run_ms: 0,
        level: LogLevel::Info,
        target: "test".into(),
        message: format!("it {id}"),
        fields: Vec::new(),
        cut: false,
    });
    Ok(LogPage {
        records: records.collect(),
        more: false,
        newest,
    })
}

/// How it ended, and the rest of what it said about the daemon.
fn ended(mut command: Child) -> (std::process::ExitStatus, String) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while command.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            command.kill().unwrap();
            panic!("the command did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut notes = String::new();
    let mut stderr = command.stderr.take().unwrap();
    stderr.read_to_string(&mut notes).unwrap();
    (command.wait().unwrap(), notes)
}

/// Starts the command once a daemon listens that gives these answers.
fn followed(folder: &Path, answers: Vec<(Option<i64>, Said)>) -> Child {
    std::thread::scope(|scope| {
        let played = scope.spawn(|| answer(folder, answers));
        let socket = folder.join(format!("{}.sock", NmDaemon::SOCKET));
        while !socket.exists() && !played.is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let command = follow(folder);
        played.join().unwrap();
        command
    })
}

#[test]
fn following_goes_on_with_the_next_daemon_until_interrupted() {
    let folder = folder();
    let folder = folder.path();
    // Record 3 did not match: nothing is asked twice for it.
    let command = followed(
        folder,
        vec![(None, page(&[1, 2], 3)), (Some(3), page(&[4], 4))],
    );
    // One that is ending, or only starting, says nothing or no more than that.
    hang_up(folder, &[]);
    let stopping = Err(Refused::NotDone(NotDone::Stopping));
    answer(folder, [(Some(4), stopping)]);
    let shown = [
        (Some(4), page(&[5], 6)),
        (Some(6), page(&[], 6)),
        // The next daemon has begun another log.
        (Some(6), page(&[], 1)),
        (Some(0), page(&[1], 1)),
    ];
    answer(folder, shown);

    // The daemon hangs up: the command is waiting for the next one now.
    hang_up(folder, &[]);
    let pid = rustix::process::Pid::from_child(&command);
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
    let mut command = command;
    let stdout = BufReader::new(command.stdout.take().unwrap());
    let shown: Vec<_> = stdout
        .lines()
        .map(|line| line.unwrap().split_once("test: ").unwrap().1.to_owned())
        .collect();
    assert_eq!(shown, ["it 1", "it 2", "it 4", "it 5", "it 1"]);
    let (status, notes) = ended(command);
    assert_eq!(status.signal(), Some(2));
    assert_eq!(notes, WAITING.repeat(2));
}

#[test]
fn following_ends_when_its_output_is_closed_also_without_a_daemon() {
    let folder = folder();
    let mut command = followed(folder.path(), vec![(None, page(&[], 0))]);
    let mut line = String::new();
    let mut stderr = BufReader::new(command.stderr.take().unwrap());
    stderr.read_line(&mut line).unwrap();
    assert_eq!(line, WAITING);
    drop(command.stdout.take());
    command.stderr = Some(stderr.into_inner());
    let (status, notes) = ended(command);
    assert_eq!((status.code(), notes.as_str()), (Some(0), ""));
}

#[test]
fn following_gives_up_when_the_next_daemon_cannot_give_its_log() {
    let in_a_file = |folder: &Path| {
        let file = NoLogs::InFile("/tmp/nm-daemon.log".into());
        answer(folder, [(Some(7), Err(Refused::Said(file)))]);
    };
    let of_another_build = |folder: &Path| {
        let name = NmDaemon::OPENING.name;
        let fingerprint = Fingerprint::from_bytes([7; 32]);
        hang_up(folder, &Opening { name, fingerprint }.encode());
    };
    for (next, said) in [
        (&in_a_file as &dyn Fn(&Path), "/tmp/nm-daemon.log"),
        (
            &of_another_build,
            "The nm-daemon that is running is from another build than this command. Restart it.",
        ),
    ] {
        let folder = folder();
        let command = followed(folder.path(), vec![(None, page(&[], 7))]);
        next(folder.path());
        let (status, notes) = ended(command);
        assert_eq!(status.code(), Some(1), "{notes}");
        let last = notes.lines().last().unwrap_or_default();
        assert!(last.contains(said), "{notes}");
    }
}
