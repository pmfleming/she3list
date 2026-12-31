//! Several real processes on one database: what only they can show.
use rustix::process::{Pid, Signal, kill_process};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use store::{
    Overflow, ReadOnly, Ready, Registration, Store, StoreConfig, TableLimit, Waiting, Why,
    WriteError, sql,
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
            .args(["--seed", &number.to_string()])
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
    let mut config = StoreConfig::new(root.join("data"));
    config.busy_wait = Duration::from_millis(600);
    config.poll = Duration::from_millis(50);
    config.retry = Duration::from_millis(50);
    config.open_wait = Duration::from_secs(5);
    config.snapshot_interval = None;
    let notes = Registration::new("notes", "notes", Overflow::Refuse)
        .migration("CREATE TABLE notes__all(id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;")
        .limit(TableLimit::RefuseBeyond {
            table: "notes__all",
            max_rows: 1000,
        });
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
    let store = start(root.path());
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
    // Once it runs again it sees the request, closes, and the file comes back.
    idle.signal(Signal::CONT);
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

fn judged(command: &str, arguments: &[&str]) {
    let root = tempfile::tempdir().unwrap();
    let output = Command::new(PROGRAM)
        .arg(command)
        .arg("--dir")
        .arg(root.path())
        .args(arguments)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("RESULT sound"),
        "{text}"
    );
}

/// Short versions of the runs described in DECISIONS.md.
#[test]
fn processes_killed_at_random_lose_nothing() {
    stress(&[
        "--layer",
        "store",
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
    let mut arguments = vec!["--layer", "store", "--seconds", "8", "--workers", "4"];
    arguments.extend(stalls);
    stress(&arguments);
}

#[test]
fn a_file_damaged_under_running_processes_is_restored() {
    let damage = ["--kill-every-ms", "0", "--damage-at", "4"];
    let mut arguments = vec!["--layer", "store", "--seconds", "12", "--workers", "4"];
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
