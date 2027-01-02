//! Several real processes on one database: what only they can show.
use rustix::process::{Pid, Signal, kill_process};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use store::{
    Copies, Files, Overflow, Problem, ReadOnly, Ready, Registration, Request, Store, StoreConfig,
    TableLimit, Waiting, Why, WriteError, sql,
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_store-stress");
const SOON: Duration = Duration::from_secs(30);

/// Another process, ended with the test.
struct Other(Child);

impl Other {
    /// `hold` begins a write transaction and stays in it; `idle` only has the
    /// store open.
    fn start(command: &str, root: &Path) -> Self {
        Self::numbered(command, root, 1)
    }

    /// `commit` commits one transaction with this number.
    fn numbered(command: &str, root: &Path, number: i64) -> Self {
        let mut child = Command::new(PROGRAM)
            .arg(command)
            .args(["--files", "shared", "--seed", &number.to_string()])
            .arg("--dir")
            .arg(root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let output = child.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");
        Self(child)
    }
    fn signal(&self, signal: Signal) {
        let pid = Pid::from_raw(self.0.id().cast_signed()).unwrap();
        kill_process(pid, signal).unwrap();
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(root: &Path) -> Store {
    start_with(root, |_, _| {})
}

fn start_with(root: &Path, change: impl FnOnce(&mut StoreConfig, &mut Registration)) -> Store {
    let mut config = StoreConfig::new(root.join("data"));
    config.files = Files::Shared;
    config.busy_wait = Duration::from_millis(600);
    config.poll = Duration::from_millis(50);
    config.retry = Duration::from_millis(50);
    config.open_wait = Duration::from_secs(5);
    config.snapshot_interval = None;
    let mut notes = Registration::new("notes", "notes", Overflow::Refuse)
        .migration("CREATE TABLE notes__all(id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;")
        .limit(TableLimit::RefuseBeyond {
            table: "notes__all",
            max_rows: 1000,
        });
    change(&mut config, &mut notes);
    Store::start(config, vec![notes])
}

async fn ready(store: &Store) -> Ready {
    store
        .namespace("notes")
        .ready_within(SOON)
        .await
        .expect("ready")
}

async fn add(notes: &Ready, body: &str) -> Result<(), WriteError> {
    let insert = "INSERT INTO notes__all(body) VALUES (?1)";
    notes.write(vec![sql!(insert, body)]).await.map(drop)
}

async fn count(notes: &Ready) -> i64 {
    let rows = notes
        .query(sql!("SELECT count(*) FROM notes__all"))
        .await
        .expect("read");
    rows[0].integer(0).unwrap()
}

/// A stopped process that has the write lock costs the others their bounded
/// wait and no more. They can still read. Its death frees them, and the next
/// writer cleans up after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_writer_elsewhere_is_waited_for_only_so_long() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path());
    let notes = ready(&store).await;
    add(&notes, "before").await.unwrap();
    let holder = Other::start("hold", root.path());
    holder.signal(Signal::STOP);
    for _ in 0..3 {
        let started = Instant::now();
        assert_eq!(add(&notes, "during").await, Err(WriteError::FileBusy));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(600), "{waited:?}");
        assert!(waited < Duration::from_millis(2500), "{waited:?}");
        assert_eq!(count(&notes).await, 1);
    }
    let noted = || std::fs::read(root.path().join("data/she3list.write.lock")).unwrap();
    // Read before the kill: afterwards somebody may already have cleaned up.
    assert_eq!(noted(), [1], "the writer's note");
    drop(holder);
    add(&notes, "after").await.unwrap();
    assert_eq!(noted(), [0]);
    assert_eq!(count(&notes).await, 2);
}

/// The first process to open the file has its own idea of what is in the log.
/// It must not make it everybody's when it needs a connection: what the others
/// have committed would be gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_process_forgets_nothing_the_others_commit() {
    let root = tempfile::tempdir().unwrap();
    // The last writer before a cold start was killed while writing to the log.
    drop(Other::numbered("commit", root.path(), 101));
    let log = root.path().join("data/she3list.db-wal");
    let mut log = std::fs::File::options().append(true).open(log).unwrap();
    log.write_all(&[7; 5000]).unwrap();
    // The reads are long on purpose, and all at once. How long they take on a
    // busy machine is not what this is about.
    let store = start_with(root.path(), |config, notes| {
        config.read_limit = Duration::from_secs(120);
        config.busy_wait = Duration::from_secs(60);
        notes.transaction_limit = Duration::from_secs(30);
    });
    let notes = ready(&store).await;
    add(&notes, "first").await.unwrap();
    let theirs = store.reader(ReadOnly {
        name: "w0",
        identity: "w0",
        versions: 1..=1,
    });
    let there = sql!("SELECT count(*) FROM w0__head");
    for number in 2..6 {
        let other = Other::numbered("commit", root.path(), 100 + number);
        add(&notes, "between").await.unwrap();
        // More at once than there are connections, and one for a snapshot.
        let long = "SELECT count(*) FROM notes__all x, notes__all y, \
                    (WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<50000) \
                    SELECT i FROM n)";
        // The first times only the snapshot: a read might stop the test before
        // the loss is noticed.
        let read = async || match number {
            2 | 3 => Ok(Vec::new()),
            _ => notes.query(sql!(long)).await,
        };
        let (a, b, c, d, e, f, snapshot) = tokio::join!(
            read(),
            read(),
            read(),
            read(),
            read(),
            read(),
            store.snapshot()
        );
        for read in [a, b, c, d, e, f] {
            read.unwrap();
        }
        snapshot.result.unwrap();
        add(&notes, "after").await.unwrap();
        // Whoever cleans up after this one empties the log.
        drop(other);
        drop(Other::start("hold", root.path()));
        add(&notes, "and on").await.unwrap();
        let rows = theirs.query(there.clone()).await.unwrap();
        assert_eq!(rows[0].integer(0), Some(number), "committed elsewhere");
    }
    assert!(store.health().last_recovery.is_none());
}

/// While the turn of a killed writer is unfinished, a process does not join the
/// others: the engine would build the shared index again under their feet. One
/// of them cleans up first, even if it never writes.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_joins_only_after_the_others_have_cleaned_up() {
    let root = tempfile::tempdir().unwrap();
    let idle = Other::start("idle", root.path());
    let holder = Other::start("hold", root.path());
    idle.signal(Signal::STOP);
    drop(holder);
    let noted = || std::fs::read(root.path().join("data/she3list.write.lock")).unwrap();
    assert_eq!(noted(), [1], "nobody was there to clean up");
    let store = start(root.path());
    let started = Instant::now();
    while !store.health().detail.contains("a writer was killed") {
        assert!(started.elapsed() < SOON, "{:?}", store.health());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!store.health().open, "{:?}", store.health());
    assert_eq!(noted(), [1]);
    idle.signal(Signal::CONT);
    let notes = ready(&store).await;
    add(&notes, "joined").await.unwrap();
    assert_eq!(count(&notes).await, 1);
    assert!(store.health().last_recovery.is_none());
}

/// Nobody replaces the file while a process that does not answer has it open.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_waits_for_every_process() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path());
    add(&ready(&store).await, "kept").await.unwrap();
    store.snapshot().await.result.unwrap();
    let idle = Other::start("idle", root.path());
    idle.signal(Signal::STOP);
    std::fs::remove_file(root.path().join("data/she3list.db")).unwrap();
    let started = Instant::now();
    let unavailable = loop {
        if let Err(error) = store.namespace("notes").ready()
            && error.why == Why::Waiting(Waiting::Recovery)
            && error.detail.contains("every process")
        {
            break error;
        }
        assert!(started.elapsed() < SOON, "{:?}", store.health());
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    let health = store.health();
    assert!(
        !health.open && health.last_recovery.is_none(),
        "{unavailable:?} {health:?}"
    );
    // Once it runs again it sees the marker and closes, and then there is
    // somebody who can say what is wrong and do something about it.
    idle.signal(Signal::CONT);
    let notes = store.namespace("notes");
    let found = loop {
        assert!(started.elapsed() < SOON, "{:?}", store.health());
        if let Some(found) = notes.broken() {
            break found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(found.problem, Problem::Missing);
    let restore = notes.recover(found.found_ms, Request::RestoreSnapshot);
    restore.await.unwrap();
    assert_eq!(count(&ready(&store).await).await, 1);
    assert!(
        store
            .health()
            .last_recovery
            .is_some_and(|last| last.restored_from_ms.is_some())
    );
}

/// Another process creates its tables while this one has connections open that
/// remember the old schema. Nobody may notice.
#[tokio::test(flavor = "multi_thread")]
async fn another_process_may_change_the_schema() {
    for first in ["read", "write", "transaction"] {
        let root = tempfile::tempdir().unwrap();
        let store = start(root.path());
        let notes = ready(&store).await;
        add(&notes, "before").await.unwrap();
        let wanted = ReadOnly {
            name: "notes",
            identity: "notes",
            versions: 1..=1,
        };
        let reader = store.reader(wanted);
        let read = || reader.query(sql!("SELECT body FROM notes__all"));
        assert_eq!(read().await.unwrap().len(), 1);
        drop(Other::start("hold", root.path()));
        match first {
            "read" => assert_eq!(read().await.unwrap().len(), 1),
            "write" => add(&notes, "after").await.unwrap(),
            _ => {
                let mut open = notes.transaction().await.unwrap();
                let count = sql!("SELECT count(*) FROM notes__all");
                assert_eq!(open.query(count).await.unwrap()[0].integer(0), Some(1));
                open.commit().await.unwrap();
            }
        }
        assert_eq!(count(&notes).await, if first == "write" { 2 } else { 1 });
    }
}

fn stress(arguments: &[&str]) {
    judged("run", arguments);
}

/// Run the stress program, which has to find nothing wrong. What it said.
fn judged(command: &str, arguments: &[&str]) -> String {
    let root = tempfile::tempdir().unwrap();
    let output = Command::new(PROGRAM)
        .arg(command)
        .arg("--dir")
        .arg(root.path())
        .args(arguments)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success() && text.contains("RESULT sound"),
        "{text}\n{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    text
}

/// Short versions of the runs described in DECISIONS.md.
#[test]
fn processes_killed_at_random_lose_nothing() {
    stress(&[
        "--layer",
        "store",
        "--files",
        "shared",
        "--seconds",
        "8",
        "--workers",
        "5",
        "--kill-every-ms",
        "400",
    ]);
}

#[test]
fn processes_stopped_at_random_lose_nothing() {
    let stalls = [
        "--kill-every-ms",
        "0",
        "--stall-every-ms",
        "800",
        "--stall-ms",
        "700",
    ];
    let mut arguments = vec!["--layer", "store", "--files", "shared"];
    arguments.extend(["--seconds", "8", "--workers", "4"]);
    arguments.extend(stalls);
    stress(&arguments);
}

#[test]
fn a_file_damaged_under_running_processes_is_restored() {
    let damage = ["--kill-every-ms", "0", "--damage-at", "4"];
    let mut arguments = vec!["--layer", "store", "--files", "shared"];
    arguments.extend(["--seconds", "12", "--workers", "4"]);
    arguments.extend(damage);
    stress(&arguments);
}

/// Large transactions, with the kills aimed at their COMMIT.
fn large(case: &str) {
    let size = ["--large-mib", "2", "--rounds", "15", "--limit", "10"];
    let mut arguments = vec!["--case", case];
    arguments.extend(size);
    judged("large", &arguments);
}

#[test]
fn a_killed_large_write_costs_the_survivors_nothing() {
    large("survivor");
}

#[test]
fn a_process_may_join_after_a_killed_large_write() {
    large("joiner");
}

#[test]
fn a_killed_large_write_is_whole_or_absent_after_a_cold_start() {
    large("cold");
}

#[test]
fn cleaning_up_after_a_killed_large_write_may_be_killed_too() {
    large("cleanup");
}

/// `commit` in a layout with a file for each namespace. It prints `ready` once
/// its transaction is confirmed; until then, `started` does not wait for it.
fn committer(root: &Path, number: i64) -> Child {
    Command::new(PROGRAM)
        .args(["commit", "--files", "per-namespace", "--seed"])
        .arg(number.to_string())
        .arg("--dir")
        .arg(root)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Read what a process prints, without waiting for it.
fn listen(child: &mut Child) -> std::sync::mpsc::Receiver<String> {
    let output = child.stdout.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let _ = send.send(line);
        }
    });
    receive
}

/// The store of a worker of the stress program.
fn start_w0(root: &Path, files: Files, copies: Copies) -> Store {
    let mut config = StoreConfig::new(root.join("data"));
    config.files = files;
    config.poll = Duration::from_millis(20);
    config.retry = Duration::from_millis(20);
    config.snapshot_interval = None;
    let same = Registration::new("w0", "w0", Overflow::Refuse)
        .copies(copies)
        .migration(
            "CREATE TABLE w0__head(tx INTEGER PRIMARY KEY, rows INTEGER NOT NULL) STRICT;
         CREATE TABLE w0__body(id INTEGER PRIMARY KEY, tx INTEGER NOT NULL, part INTEGER NOT NULL, payload TEXT NOT NULL) STRICT;
         CREATE INDEX w0__body_tx ON w0__body(tx);",
        )
        .limit(TableLimit::RefuseBeyond {
            table: "w0__head",
            max_rows: 1_000_000,
        })
        .limit(TableLimit::RefuseBeyond {
            table: "w0__body",
            max_rows: 1_000_000,
        });
    Store::start(config, vec![same])
}

async fn numbers_in(store: &Store) -> Vec<i64> {
    let ready = store.namespace("w0").ready_within(SOON).await.unwrap();
    let rows = ready.query(sql!("SELECT tx FROM w0__head ORDER BY tx"));
    let found = rows.await.unwrap();
    found.iter().map(|row| row.integer(0).unwrap()).collect()
}

/// What is in the file of `w0`, once nobody has it any more.
async fn numbers(root: &Path) -> Vec<i64> {
    let store = start_w0(root, Files::PerNamespace, Copies::Snapshots);
    let found = numbers_in(&store).await;
    assert!(store.health().last_recovery.is_none());
    assert!(store.shutdown(SOON).await);
    found
}

/// Two processes answer at the same time, and both are killed while the
/// database is being replaced, again and again. The next process finishes what
/// was chosen without asking, or asks if nothing was begun. Whatever happens,
/// the damaged file and the snapshot are there in the end, complete.
///
/// Or, in the case `never`: a namespace that may keep nothing starts empty
/// without a question, and nothing of the old data is left. Nor in the case
/// `delete`, where the person has chosen that.
async fn killed_while_replacing(files: Files, choice: &str) {
    let (stem, layout) = match files {
        Files::Shared => ("she3list", "shared"),
        Files::PerNamespace => ("she3list.w0", "per-namespace"),
    };
    let (request, copies) = match choice {
        "empty" => (Some(Request::StartEmpty), Copies::Snapshots),
        "delete" => (Some(Request::DeleteAndStartEmpty), Copies::AskEachTime),
        "never" => (None, Copies::Never),
        _ => (Some(Request::RestoreSnapshot), Copies::Snapshots),
    };
    let (mut begun, mut finished) = (0, 0);
    for round in 0..12_u64 {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let store = start_w0(root.path(), files, Copies::Snapshots);
        let ready = store.namespace("w0").ready_within(SOON).await.unwrap();
        let insert = "INSERT INTO w0__body(tx,part,payload) VALUES (?1,?2,?3)";
        let head = "INSERT INTO w0__head(tx,rows) VALUES (?1,1)";
        for tx in 1..=20 {
            let text = "x".repeat(60_000);
            let write = vec![sql!(insert, tx, 0, text), sql!(head, tx)];
            ready.write(write).await.unwrap();
        }
        let snapshot = store.snapshot().await.result.unwrap();
        let copy = std::fs::read(&snapshot).unwrap();
        ready.write(vec![sql!(head, 21)]).await.unwrap();
        assert!(store.shutdown(SOON).await);
        let main = data.join(format!("{stem}.db"));
        let log = data.join(format!("{stem}.db-wal"));
        let _ = std::fs::remove_file(&log);
        let damaged = [&[0; 4096][..], &std::fs::read(&main).unwrap()].concat();
        std::fs::write(&main, &damaged).unwrap();

        let working = data.join(format!("{stem}.recovering"));
        let report = match files {
            Files::Shared => data.join("last-recovery"),
            Files::PerNamespace => data.join("she3list.w0.last-recovery"),
        };
        for kill in 0..3 {
            let mut pair = [1, 2].map(|_| {
                Command::new(PROGRAM)
                    .args(["choose", "--files", layout, "--case", choice, "--dir"])
                    .arg(root.path())
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap()
            });
            let since = Instant::now();
            while !working.exists() && !report.exists() {
                assert!(since.elapsed() < SOON, "nobody began");
                std::thread::sleep(Duration::from_micros(50));
            }
            std::thread::sleep(Duration::from_micros(round * 150 + kill * 40));
            for child in &mut pair {
                child.kill().unwrap();
            }
            for child in &mut pair {
                child.wait().unwrap();
            }
            begun += usize::from(working.exists());
            finished += usize::from(report.exists());
        }
        let store = start_w0(root.path(), files, copies);
        let expected = match request {
            Some(Request::RestoreSnapshot) => Vec::from_iter(1..=20),
            _ => Vec::new(),
        };
        // It was begun, so nobody is asked again.
        assert_eq!(numbers_in(&store).await, expected, "round {round}");
        assert_eq!(store.namespace("w0").broken(), None);
        let health = store.health();
        let record = health.last_recovery.expect("a report");
        assert_eq!(record.chosen, request);
        assert_eq!(record.restored_from_ms.is_some(), !expected.is_empty());
        assert!(!working.exists());
        if copies != Copies::Snapshots {
            assert!(record.deleted && record.moved_aside.is_empty());
            assert!(health.set_aside.is_empty() && !snapshot.exists());
            assert!(store.shutdown(SOON).await);
            continue;
        }
        let same = |path: &&std::path::PathBuf| std::fs::read(path).unwrap() == damaged;
        assert_eq!(health.set_aside.iter().filter(same).count(), 1, "{round}");
        assert!(record.moved_aside.iter().any(|path| same(&path)));
        assert!(std::fs::read(&snapshot).unwrap() == copy, "the snapshot");
        assert!(store.shutdown(SOON).await);
    }
    println!("{files:?} {choice}: {begun} kills in the middle, {finished} after the end");
    assert!(begun > 0, "no kill met the replacement");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_of_the_shared_file_may_be_killed() {
    killed_while_replacing(Files::Shared, "restore").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_of_an_own_file_may_be_killed() {
    killed_while_replacing(Files::PerNamespace, "restore").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_without_copies_may_be_killed() {
    killed_while_replacing(Files::PerNamespace, "never").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_that_was_chosen_may_be_killed() {
    killed_while_replacing(Files::PerNamespace, "delete").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_start_may_be_killed() {
    killed_while_replacing(Files::Shared, "empty").await;
    killed_while_replacing(Files::PerNamespace, "empty").await;
}

/// A service manager starts the next process at once. It gets the file as soon
/// as the old one is really gone, with everything that one had confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn a_quick_restart_takes_the_file_over() {
    let root = tempfile::tempdir().unwrap();
    let mut old: Option<Child> = None;
    for number in 1..=20 {
        if let Some(old) = &mut old {
            old.kill().unwrap(); // and nobody waits for it
        }
        let started = Instant::now();
        let mut new = committer(root.path(), number);
        let said = listen(&mut new).recv_timeout(SOON);
        assert_eq!(said.as_deref(), Ok("ready"), "{number}");
        assert!(started.elapsed() < Duration::from_secs(10));
        if let Some(mut old) = old.replace(new) {
            old.wait().unwrap();
        }
    }
    let mut last = old.unwrap();
    last.kill().unwrap();
    last.wait().unwrap();
    assert_eq!(numbers(root.path()).await, Vec::from_iter(1..=20));
}

/// Of two copies that start at once, one has the file. The other one gets it
/// when that one ends, and not before.
#[tokio::test(flavor = "multi_thread")]
async fn of_two_copies_one_has_the_file() {
    let root = tempfile::tempdir().unwrap();
    for round in 0..6 {
        let mut pair = [1, 2].map(|number| committer(root.path(), round * 2 + number));
        let heard = pair.each_mut().map(listen);
        let begun = Instant::now();
        let first = loop {
            assert!(begun.elapsed() < SOON);
            match heard.iter().position(|heard| heard.try_recv().is_ok()) {
                Some(first) => break first,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let second = 1 - first;
        let early = heard[second].recv_timeout(Duration::from_millis(400));
        assert!(early.is_err(), "both have it");
        pair[first].kill().unwrap();
        let said = heard[second].recv_timeout(SOON);
        assert_eq!(said.as_deref(), Ok("ready"));
        for child in &mut pair {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
    assert_eq!(numbers(root.path()).await, Vec::from_iter(1..=12));
}

/// Somebody deletes the lock file of a running service and starts a second one.
/// The engine's own lock is still there, so the second one touches nothing
/// until the first has noticed and let go.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_lock_does_not_let_two_processes_write() {
    let root = tempfile::tempdir().unwrap();
    for round in 0..5 {
        let mut first = committer(root.path(), round * 2 + 1);
        let heard = listen(&mut first);
        assert_eq!(heard.recv_timeout(SOON).as_deref(), Ok("ready"));
        std::fs::remove_file(root.path().join("data/w0.owner.lock")).unwrap();
        let mut second = committer(root.path(), round * 2 + 2);
        // The first may be quicker and keep the file; then it ends.
        let said = listen(&mut second);
        let early = said.recv_timeout(Duration::from_secs(1));
        first.kill().unwrap();
        first.wait().unwrap();
        if early.is_err() {
            assert_eq!(said.recv_timeout(SOON).as_deref(), Ok("ready"));
        }
        second.kill().unwrap();
        second.wait().unwrap();
    }
    assert_eq!(numbers(root.path()).await, Vec::from_iter(1..=10));
}

/// Everything at once: kills while others are dying, waiting or starting twice.
#[test]
fn processes_with_files_of_their_own_lose_nothing() {
    let mut arguments = vec!["--layer", "store", "--files", "per-namespace"];
    arguments.extend(["--seconds", "8", "--workers", "5"]);
    arguments.extend(["--kill-every-ms", "300", "--restarts", "mixed"]);
    stress(&arguments);
}

/// Every second kill is aimed at a process that empties its log, or stores the first change
/// after that. An aimed kill may still miss, so what the killed ones left has to show that each
/// of the two moments was hit. Most runs hit both several times. On a busy computer, as while
/// the other tests run, the signal often comes too late; then the run is made again with other
/// chances, and has to be sound as well.
#[test]
fn processes_killed_while_their_logs_begin_again_lose_nothing() {
    // The note still says that the log is being emptied, and the log has its pages.
    const EMPTIES: &str = "\"log=emptied, with pages\"";
    // The note was written before the first change, and no other has followed.
    const FIRST: &str = "\"log=begun, ";
    let mut said = String::new();
    for seed in ["1", "2", "3", "4", "5", "6", "7", "8"] {
        let mut arguments = vec!["--layer", "store", "--files", "per-namespace"];
        arguments.extend(["--seconds", "20", "--workers", "3", "--rows", "10"]);
        arguments.extend(["--kill-every-ms", "150", "--restarts", "mixed"]);
        arguments.extend(["--aim", "log", "--keep", "100000", "--seed", seed]);
        let text = judged("run", &arguments);
        let aimed = text.lines().find(|line| line.starts_with("aimed kills"));
        said += aimed.expect("the program says what its aimed kills hit");
        said.push('\n');
        if said.contains(EMPTIES) && said.contains(FIRST) {
            println!("{said}");
            return;
        }
    }
    panic!("no kill hit one of the two moments:\n{said}");
}

/// One file is damaged, its owner is killed again and again while it restores
/// it, and the others go on.
#[test]
fn damage_to_one_file_costs_the_others_nothing() {
    let mut arguments = vec!["--layer", "store", "--files", "per-namespace"];
    arguments.extend(["--seconds", "12", "--workers", "4"]);
    arguments.extend(["--kill-every-ms", "300", "--damage-at", "4"]);
    stress(&arguments);
}

fn alone(case: &str) {
    let size = ["--large-mib", "2", "--rounds", "15", "--limit", "10"];
    let mut arguments = vec!["--case", case];
    arguments.extend(size);
    judged("alone", &arguments);
}

#[test]
fn a_killed_large_write_in_an_own_file_is_whole_or_absent() {
    alone("cold");
    alone("survivor");
}

#[test]
fn a_large_write_may_be_followed_by_a_quick_restart() {
    alone("overlap");
    alone("twins");
}

#[test]
fn a_process_may_be_killed_during_its_own_snapshot_or_restore() {
    alone("snapshot");
    alone("restore");
}
