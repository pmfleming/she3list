//! `debug logs` as a program: without a daemon, and with one that comes and goes.
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::{net::UnixListener, process::ExitStatusExt as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nm_api::{
    ApiError,
    params::LogLevel,
    replies::{LogPage, LogRecord, success},
};
use serde_json::{Value, json};

#[test]
fn without_a_daemon_there_is_no_log_and_the_command_says_so() {
    let folder = tempfile::tempdir().unwrap();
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
        .args(["debug", "logs", "--follow", "--json", "--grep", "it"])
        .env_clear()
        .env("XDG_RUNTIME_DIR", folder)
        .env("XDG_STATE_HOME", folder.join("state"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Plays a daemon for one connection: each question has to have this `after`.
fn answer(listener: &UnixListener, answers: &[(Option<i64>, Value)]) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => panic!("the command does not connect: {error}"),
        }
    };
    let mut stream = BufReader::new(stream);
    for (after, reply) in answers {
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        let question: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(question["method"], "daemon.logs");
        assert_eq!(question["params"]["contains"], "it");
        assert_eq!(question["params"]["after"], json!(after));
        let line = json!({"kind": "response", "id": question["id"], "response": reply});
        writeln!(stream.get_mut(), "{line}").unwrap();
    }
}

fn page(records: &[i64], newest: i64) -> Value {
    let records = records.iter().map(|&id| LogRecord {
        id,
        timestamp_ms: id,
        run_ms: 0,
        level: LogLevel::Info,
        target: "test".into(),
        message: "it".into(),
        fields: json!({}),
        cut: false,
    });
    success(json!({ "logs": LogPage {
        records: records.collect(),
        more: false,
        newest,
    } }))
}

fn refusal(code: &str, message: &str) -> Value {
    nm_api::refusal::refusal(ApiError::new(code, message))
}

fn listen(folder: &Path) -> UnixListener {
    let socket = folder.join("nm-daemon.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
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

#[test]
fn following_goes_on_with_the_next_daemon_until_interrupted() {
    let folder = tempfile::tempdir().unwrap();
    let listener = listen(folder.path());
    let command = follow(folder.path());
    // Record 3 did not match: nothing is asked twice for it.
    answer(
        &listener,
        &[(None, page(&[1, 2], 3)), (Some(3), page(&[4], 4))],
    );
    let listener = listen(folder.path());
    // One that is ending, or only starting, says nothing or no more than that.
    answer(&listener, &[]);
    answer(
        &listener,
        &[(Some(4), refusal("internal-error", "stopped"))],
    );
    let shown = [
        (Some(4), page(&[5], 6)),
        (Some(6), page(&[], 6)),
        // The next daemon has begun another log.
        (Some(6), page(&[], 1)),
        (Some(0), page(&[1], 1)),
    ];
    answer(&listener, &shown);

    // The daemon hangs up: the command is waiting for the next one now.
    answer(&listener, &[]);
    let pid = rustix::process::Pid::from_child(&command);
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
    let mut command = command;
    let stdout = BufReader::new(command.stdout.take().unwrap());
    let ids: Vec<_> = stdout
        .lines()
        .map(|line| {
            let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
            line["timestamp_ms"].as_i64().unwrap()
        })
        .collect();
    assert_eq!(ids, [1, 2, 4, 5, 1]);
    let (status, notes) = ended(command);
    assert_eq!(status.signal(), Some(2));
    assert_eq!(notes, WAITING.repeat(2));
}

#[test]
fn following_ends_when_its_output_is_closed_also_without_a_daemon() {
    let folder = tempfile::tempdir().unwrap();
    let listener = listen(folder.path());
    let mut command = follow(folder.path());
    answer(&listener, &[(None, page(&[], 0))]);
    drop(listener);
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
    let older = "unsupported D-Bus method key: daemon.logs";
    let in_a_file = "This daemon writes its log to /tmp/nm-daemon.log";
    for (code, message, said) in [
        (
            "validation-error",
            older,
            "The nm-daemon that is running is from before this command and cannot give its \
             log. Restart it.",
        ),
        ("not-found", in_a_file, in_a_file),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let listener = listen(folder.path());
        let command = follow(folder.path());
        answer(&listener, &[(None, page(&[], 7))]);
        answer(&listener, &[(Some(7), refusal(code, message))]);
        let (status, notes) = ended(command);
        assert_eq!(status.code(), Some(1));
        assert!(notes.ends_with(&format!("{said}\n")), "{notes}");
    }
}
