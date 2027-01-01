//! What this crate relies on in Turso, checked on the bare engine. When
//! the engine is upgraded, this says first what has changed.
use std::{
    panic::AssertUnwindSafe,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use turso::core::{
    self, Connection, Database, DatabaseOpts, OpenFlags, OpenOptions, SqliteDialect, StepResult,
    UnixIO, Value,
};

fn open(path: &Path, flags: OpenFlags, multiprocess: bool) -> core::Result<Arc<Database>> {
    let options = OpenOptions::new(Arc::new(SqliteDialect))
        .flags(flags)
        .db_opts(DatabaseOpts::new().with_multiprocess_wal(multiprocess));
    Database::open(Arc::new(UnixIO::new()?), path.to_str().unwrap(), options)
}

fn rows(connection: &Arc<Connection>, sql: &str) -> Result<Vec<Vec<Value>>, String> {
    let text = |error: core::LimboError| error.to_string();
    let mut statement = connection.prepare(sql).map_err(text)?;
    statement.run_collect_rows().map_err(text)
}

fn cell(connection: &Arc<Connection>, sql: &str) -> String {
    rows(connection, sql).unwrap()[0][0].to_string()
}

const SCHEMA: [&str; 7] = [
    "PRAGMA synchronous=FULL",
    "CREATE TABLE a__t(id INTEGER PRIMARY KEY, v TEXT NOT NULL, ts INTEGER) STRICT",
    "CREATE INDEX a__i ON a__t(ts)",
    "CREATE TABLE a__log(id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT)",
    "CREATE TRIGGER a__tr AFTER INSERT ON a__t BEGIN INSERT INTO a__log(v) VALUES (NEW.v); END",
    "PRAGMA application_id=1234",
    "PRAGMA user_version=7",
];

fn filled(path: &Path, count: usize, multiprocess: bool) -> (Arc<Database>, Arc<Connection>) {
    let database = open(path, OpenFlags::default(), multiprocess).unwrap();
    let connection = database.connect().unwrap();
    for sql in SCHEMA {
        connection.execute(sql).unwrap();
    }
    connection.execute("BEGIN IMMEDIATE").unwrap();
    for index in 0..count {
        let body = "x".repeat(100);
        let sql = format!("INSERT INTO a__t VALUES({index},'row {index} {body}',{index})");
        connection.execute(sql).unwrap();
    }
    connection.execute("COMMIT").unwrap();
    (database, connection)
}

/// `VACUUM INTO` copies a consistent state while another connection has a
/// write open, in single-process and in multi-process mode, and the copy
/// passes the integrity check with its schema and version numbers intact.
#[test]
fn vacuum_into_copies_a_consistent_state() {
    for multiprocess in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (database, writer) = filled(&root.path().join("a.db"), 3000, multiprocess);
        writer.execute("BEGIN IMMEDIATE").unwrap();
        writer
            .execute("INSERT INTO a__t VALUES(-1,'uncommitted',0)")
            .unwrap();
        let other = database.connect().unwrap();
        let copy = root.path().join("copy.db");
        let vacuum = format!("VACUUM INTO '{}'", copy.display());
        rows(&other, &vacuum).unwrap();
        assert!(rows(&other, &vacuum).is_err(), "it must not replace a file");
        writer.execute("COMMIT").unwrap();
        assert!(rows(&writer, "BEGIN").is_ok() && rows(&writer, &vacuum).is_err());

        let copied = open(&copy, OpenFlags::ReadOnly, false).unwrap();
        let copied = copied.connect().unwrap();
        assert_eq!(cell(&copied, "PRAGMA integrity_check"), "ok");
        assert_eq!(cell(&copied, "SELECT count(*) FROM a__t"), "3000");
        assert_eq!(cell(&copied, "SELECT count(*) FROM a__log"), "3000");
        assert_eq!(cell(&copied, "PRAGMA application_id"), "1234");
        assert_eq!(cell(&copied, "PRAGMA user_version"), "7");
        let kinds = "SELECT group_concat(name) FROM (SELECT name FROM sqlite_schema \
                     WHERE name LIKE 'a\\_\\_%' ESCAPE '\\' ORDER BY name)";
        assert_eq!(cell(&copied, kinds), "a__i,a__log,a__t,a__tr");
        assert!(
            copied.execute("DELETE FROM a__t").is_err(),
            "it was opened read-only"
        );
    }
}

/// A page that was overwritten anywhere is found. A flipped bit inside a value
/// is not: there are no checksums.
#[test]
fn the_integrity_check_finds_an_overwritten_page() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (database, connection) = filled(&path, 3000, false);
    rows(&connection, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    drop((database, connection));
    let good = std::fs::read(&path).unwrap();
    let sound = |bytes: &[u8]| {
        let copy = root.path().join("bad.db");
        std::fs::write(&copy, bytes).unwrap();
        // The engine may also panic on nonsense; this crate contains that.
        std::panic::catch_unwind(|| -> Result<bool, String> {
            let text = |error: core::LimboError| error.to_string();
            let database = open(&copy, OpenFlags::ReadOnly, false).map_err(text)?;
            let connection = database.connect().map_err(text)?;
            let found = rows(&connection, "PRAGMA integrity_check")?;
            Ok(found.len() == 1 && found[0][0].to_string() == "ok")
        })
        .is_ok_and(|checked| checked == Ok(true))
    };
    assert!(sound(&good));
    for page in (0..good.len() / 4096).step_by(5) {
        for fill in [0_u8, 0xff, 0x5a] {
            let mut bad = good.clone();
            bad[page * 4096..(page + 1) * 4096].fill(fill);
            assert!(
                !sound(&bad),
                "page {page} filled with {fill:#x} went unnoticed"
            );
        }
    }
    let mut flipped = good.clone();
    let value = flipped
        .windows(8)
        .position(|part| part == b"xxxxxxxx")
        .unwrap();
    flipped[value + 4] = b'y';
    assert!(sound(&flipped), "Turso has learned to find this; use it");
}

/// The engine stops a statement by itself, and the transaction can still be
/// rolled back.
#[test]
fn a_statement_can_be_given_a_time_limit() {
    let root = tempfile::tempdir().unwrap();
    let (_database, connection) = filled(&root.path().join("a.db"), 1, true);
    connection.execute("BEGIN IMMEDIATE").unwrap();
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n) \
                   INSERT INTO a__log(v) SELECT i FROM n";
    let mut statement = connection.prepare(endless).unwrap();
    statement.set_query_timeout_override(Some(Some(Duration::from_millis(100))));
    let started = Instant::now();
    let ended = loop {
        match statement.step().unwrap() {
            StepResult::IO | StepResult::Yield => statement._io().step().unwrap(),
            StepResult::Sleep { duration } => std::thread::sleep(duration),
            other => break matches!(other, StepResult::Interrupt),
        }
    };
    assert!(
        ended && started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    drop(statement);
    if !connection.get_auto_commit() {
        connection.execute("ROLLBACK").unwrap();
    }
    assert_eq!(cell(&connection, "SELECT count(*) FROM a__log"), "1");
}

/// The engine opens the log once, cuts it to nothing in its place and never makes
/// another one, so a log that is not the same file was deleted or replaced by
/// somebody else. The same holds for the index that several processes share.
/// `Layout::beside_open` relies on it.
#[test]
fn the_log_stays_the_same_file() {
    use std::os::unix::fs::MetadataExt as _;
    for multiprocess in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.db");
        let (database, connection) = filled(&path, 2000, multiprocess);
        connection.wal_auto_actions_disable();
        let which = || {
            let names = ["-wal", "-tshm"].map(|end| format!("{}{end}", path.display()));
            names.map(|name| {
                let meta = std::fs::metadata(name).ok()?;
                Some((meta.ino(), meta.created().unwrap()))
            })
        };
        let first = which();
        assert_eq!(
            first.map(|there| there.is_some()),
            [true, multiprocess],
            "what there is"
        );
        let other = database.connect().unwrap();
        other.wal_auto_actions_disable();
        for round in 0..20 {
            let sql = format!("INSERT INTO a__t VALUES({},'more',1)", 10_000 + round);
            connection.execute(sql).unwrap();
            let mode = ["PASSIVE", "FULL", "RESTART", "TRUNCATE"][round % 4];
            let writer = if round % 3 == 0 { &other } else { &connection };
            rows(writer, &format!("PRAGMA wal_checkpoint({mode})")).unwrap();
            assert_eq!(which(), first, "{mode}");
            if round == 10 {
                let copy = root.path().join("copy.db");
                rows(&other, &format!("VACUUM INTO '{}'", copy.display())).unwrap();
                if multiprocess {
                    assert!(
                        join(
                            &path,
                            "INSERT INTO a__t VALUES(1,'x',1) ON CONFLICT DO NOTHING"
                        )
                        .wait()
                        .unwrap()
                        .success()
                    );
                }
            }
        }
        drop((other, connection, database));
        assert_eq!(which(), first, "closed");
        drop(open(&path, OpenFlags::default(), multiprocess).unwrap());
        assert_eq!(which(), first, "opened again");
    }
}

/// What was committed into a log that somebody has deleted is not in the files any
/// more, and no check misses it. But the engine still has that log open, and as long
/// as it does, a checkpoint saves all of it. `turns::leave_no_log` relies on that.
#[test]
fn a_deleted_log_can_be_saved_while_it_is_open() {
    for multiprocess in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.db");
        let (_database, connection) = filled(&path, 100, multiprocess);
        connection.wal_auto_actions_disable();
        rows(&connection, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        connection
            .execute("DELETE FROM a__t WHERE id < 50")
            .unwrap();
        std::fs::remove_file(log(&path)).unwrap();
        connection
            .execute("DELETE FROM a__t WHERE id < 90")
            .unwrap();
        let left = |name: &str| {
            let copy = root.path().join(name);
            std::fs::copy(&path, &copy).unwrap();
            let copy = open(&copy, OpenFlags::default(), false).unwrap();
            let copy = copy.connect().unwrap();
            assert_eq!(cell(&copy, "PRAGMA integrity_check"), "ok");
            cell(&copy, "SELECT count(*) FROM a__t")
        };
        assert_eq!(left("killed.db"), "100", "without a word");
        assert_eq!(cell(&connection, "PRAGMA wal_checkpoint(TRUNCATE)"), "0");
        assert_eq!(left("saved.db"), "10");
    }
}
// Canaries. Each passes while the engine has a fault that this crate works
// around, and fails when the fault is gone. Then delete the canary and the
// code it names.

/// A crash image: the files as they are while the database is open.
fn crash(path: &Path, to: &Path) {
    for suffix in ["", "-wal", "-tshm"] {
        let name = |path: &Path| format!("{}{suffix}", path.display());
        if Path::new(&name(path)).exists() {
            std::fs::copy(name(path), name(to)).unwrap();
        }
    }
}

/// `VACUUM INTO` copies what its connection saw last, not what is there.
/// Fixed upstream in 1565c512ca. Then delete the look before `VACUUM INTO` in
/// `src/snapshots.rs`.
#[test]
fn canary_vacuum_into_takes_no_snapshot_of_its_own() {
    let root = tempfile::tempdir().unwrap();
    let (database, writer) = filled(&root.path().join("a.db"), 10, true);
    let other = database.connect().unwrap();
    assert_eq!(cell(&other, "SELECT count(*) FROM a__t"), "10");
    writer
        .execute("INSERT INTO a__t VALUES(100,'later',0)")
        .unwrap();
    let copy = root.path().join("copy.db");
    rows(&other, &format!("VACUUM INTO '{}'", copy.display())).unwrap();
    let copied = open(&copy, OpenFlags::ReadOnly, false).unwrap();
    let copied = copied.connect().unwrap();
    assert_eq!(
        cell(&copied, "SELECT count(*) FROM a__t"),
        "10",
        "the fault is gone"
    );
}

/// A path with a quotation mark cannot be written into `VACUUM INTO`, however
/// it is escaped. Then delete the filter on `partial` in `src/snapshots.rs`.
#[test]
fn canary_vacuum_into_cannot_take_a_quotation_mark() {
    let root = tempfile::tempdir().unwrap();
    let (_database, connection) = filled(&root.path().join("a.db"), 1, true);
    let copy = root.path().join("it's.db");
    let escaped = copy.display().to_string().replace('\'', "''");
    let _ = rows(&connection, &format!("VACUUM INTO '{escaped}'"));
    assert!(!copy.exists(), "the fault is gone");
}

/// The first process to open the file after a crash believes the shared index
/// about the log instead of verifying it: turso#12615. Then stop deleting
/// `-tshm` in `check_main` in `src/session.rs`.
#[test]
fn canary_a_damaged_log_is_believed_after_a_crash() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (_database, connection) = filled(&path, 1, true);
    connection
        .execute("INSERT INTO a__t VALUES(100,'marker',0)")
        .unwrap();
    let image = root.path().join("b.db");
    crash(&path, &image);
    let log = format!("{}-wal", image.display());
    let mut bytes = std::fs::read(&log).unwrap();
    let last = bytes
        .windows(6)
        .rposition(|part| part == b"marker")
        .unwrap();
    bytes[last..last + 6].copy_from_slice(b"wrong!");
    std::fs::write(&log, bytes).unwrap();
    let wrong = "SELECT count(*) FROM a__log WHERE v='wrong!'";
    let found = |path: &Path| {
        let database = open(path, OpenFlags::default(), true).unwrap();
        cell(&database.connect().unwrap(), wrong)
    };
    let without = root.path().join("c.db");
    crash(&image, &without);
    std::fs::remove_file(format!("{}-tshm", without.display())).unwrap();
    assert_eq!(found(&without), "0", "the workaround works");
    assert_eq!(found(&image), "1", "the fault is gone");
}

/// Pages that a transaction spilled into the log before its process was
/// killed stop the next writer: turso#9005. A writer killed while committing
/// leaves the same. Then drop `cache_spill=OFF` in `configure_writer` in
/// `src/engine.rs`, if memory matters, and the cleaning up in `begin` in
/// `src/turns.rs`.
#[test]
fn canary_a_dead_writers_spilled_pages_stop_the_next() {
    let survives = |spill: &str, first: &[&str]| {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.db");
        let (_database, connection) = filled(&path, 1, true);
        connection.execute("PRAGMA cache_size=20").unwrap();
        connection
            .execute(format!("PRAGMA cache_spill={spill}"))
            .unwrap();
        connection.execute("BEGIN IMMEDIATE").unwrap();
        for index in 0..500 {
            let body = "y".repeat(1000);
            connection
                .execute(format!(
                    "INSERT INTO a__t VALUES({},'{body}',0)",
                    1000 + index
                ))
                .unwrap();
        }
        let image = root.path().join("b.db");
        crash(&path, &image);
        std::panic::catch_unwind(|| {
            let database = open(&image, OpenFlags::default(), true).unwrap();
            let connection = database.connect().unwrap();
            for sql in first {
                rows(&connection, sql).unwrap();
            }
            connection
                .execute("INSERT INTO a__t VALUES(5000,'next',0)")
                .unwrap();
        })
        .is_ok()
    };
    assert!(survives("OFF", &[]), "the workaround works");
    let cleaning = [
        "BEGIN IMMEDIATE",
        "ROLLBACK",
        "PRAGMA wal_checkpoint(TRUNCATE)",
    ];
    assert!(survives("ON", &cleaning), "the cleaning up works");
    assert!(!survives("ON", &[]), "the fault is gone");
}

/// Why a panic is not proof of damage. A writer killed halfway through a large
/// transaction that spilled makes the next one panic, once. The same process
/// then tries again with new handles and finds a sound database, with every
/// committed row and nothing of the dead transaction. When this fails because
/// nothing panics any more, `insist` in `src/session.rs` may accept a panic as
/// an answer; the canary above names the rest.
#[test]
fn canary_a_sound_database_panics_once_after_a_large_write_was_killed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (_database, connection) = filled(&path, 100, true);
    connection.execute("PRAGMA cache_size=-1024").unwrap();
    connection.execute("BEGIN IMMEDIATE").unwrap();
    let body = "y".repeat(16 << 10);
    for index in 1000..1256 {
        let sql = format!("INSERT INTO a__t VALUES({index},'{body}',0)");
        connection.execute(sql).unwrap();
    }
    let image = root.path().join("b.db");
    crash(&path, &image);
    let mut opened = std::sync::Weak::new();
    let mut write = |id: i32| {
        let database = open(&image, OpenFlags::default(), true).unwrap();
        opened = Arc::downgrade(&database);
        let connection = database.connect().unwrap();
        connection
            .execute(format!("INSERT INTO a__t VALUES({id},'next',0)"))
            .unwrap();
        cell(&connection, "PRAGMA integrity_check")
    };
    let panic =
        std::panic::catch_unwind(AssertUnwindSafe(|| write(5000))).expect_err("the fault is gone");
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(
        message.contains("must increase monotonically"),
        "another panic: {message}"
    );
    let again = std::panic::catch_unwind(AssertUnwindSafe(|| write(5001))).expect("only once");
    assert_eq!(again, "ok");
    assert_eq!(opened.strong_count(), 0, "a panic leaves nothing open");
    let database = open(&image, OpenFlags::default(), true).unwrap();
    let connection = database.connect().unwrap();
    let count = |which: &str| {
        let sql = format!("SELECT count(*) FROM a__t WHERE id {which}");
        cell(&connection, &sql)
    };
    assert_eq!(count("< 100"), "100", "committed before");
    assert_eq!(count("BETWEEN 1000 AND 1255"), "0", "never committed");
    assert_eq!(count("= 5001"), "1");
    // Its frames were on disk when the engine panicked: a COMMIT that panics
    // has an unknown outcome, and may well have succeeded.
    assert_eq!(count("= 5000"), "1");
}

/// A process that opened the database after a crash, and so read the log
/// itself, frees the reader slots of its own running transactions whenever it
/// makes another connection. The transaction panics when it ends, and until
/// then a checkpoint elsewhere does not see it. When this and the next one are
/// fixed, connections may be made whenever they are needed: then delete
/// `Opened::connections` and `Only` in `src/session.rs`.
#[test]
fn canary_connecting_frees_the_reader_slots_of_the_same_process() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (_database, _connection) = filled(&path, 10, true);
    let survives = |name: &str, connect_meanwhile: bool| {
        let image = root.path().join(name);
        crash(&path, &image);
        // As `check_main` does, so that the engine reads the log.
        std::fs::remove_file(format!("{}-tshm", image.display())).unwrap();
        std::panic::catch_unwind(|| {
            let database = open(&image, OpenFlags::default(), true).unwrap();
            let reader = database.connect().unwrap();
            let second = (!connect_meanwhile).then(|| database.connect().unwrap());
            reader.execute("BEGIN").unwrap();
            assert_eq!(cell(&reader, "SELECT count(*) FROM a__t"), "10");
            let second = second.unwrap_or_else(|| database.connect().unwrap());
            reader.execute("ROLLBACK").unwrap();
            drop(second);
        })
        .map_err(|panic| panic.downcast_ref::<String>().cloned().unwrap_or_default())
    };
    assert_eq!(survives("b.db", false), Ok(()), "the workaround works");
    let message = survives("c.db", true).expect_err("the fault is gone");
    assert!(
        message.contains("reader slot released by non-owner"),
        "another panic: {message}"
    );
}

/// The same process, if it was the first to open the file, also replaces the
/// shared index of the log by what it knows itself. What another process has
/// committed is not in there, and the next checkpoint throws it away, without
/// a word from the integrity check.
#[test]
fn canary_connecting_forgets_what_other_processes_committed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (_database, _connection) = filled(&path, 10, true);
    let kept = |name: &str, connect_later: bool| {
        let image = root.path().join(name);
        crash(&path, &image);
        std::fs::remove_file(format!("{}-tshm", image.display())).unwrap();
        let database = open(&image, OpenFlags::default(), true).unwrap();
        let connect = || {
            let connection = database.connect().unwrap();
            connection.wal_auto_actions_disable();
            connection
        };
        let ours = connect();
        let early = (!connect_later).then(connect);
        rows(&ours, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let other = join(&image, "UPDATE a__t SET v='theirs' WHERE id=5").wait();
        assert!(other.unwrap().success());
        ours.execute("INSERT INTO a__log(v) VALUES('ours')")
            .unwrap();
        let late = connect_later.then(connect);
        ours.execute("INSERT INTO a__log(v) VALUES('ours')")
            .unwrap();
        rows(&ours, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        assert_eq!(cell(&ours, "PRAGMA integrity_check"), "ok");
        drop((early, late));
        cell(&ours, "SELECT v FROM a__t WHERE id=5") == "theirs"
    };
    assert!(kept("b.db", false), "the workaround works");
    assert!(!kept("c.db", true), "the fault is gone");
}

/// Databases on which a writer was killed after it had written its COMMIT to
/// the log and before it entered it into the shared index. A process that
/// opens such a file finds that commit, empties the index, and builds it again
/// for everybody. The two canaries below show what that does to a process that
/// has the file open already. When both are fixed, delete `UNFINISHED`,
/// `READING` and what uses them in `session::open`, and `turns::relieve`.
struct Killed {
    root: tempfile::TempDir,
    /// The same number of commits for one victim after the other.
    commits: Vec<Vec<u8>>,
}

/// Every row says "old" in the database file and "new" in the log.
const ROWS: usize = 12_000;

impl Killed {
    fn new(victims: usize) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.db");
        let (_database, writer) = filled(&path, 0, true);
        writer.wal_auto_actions_disable();
        let text = "x".repeat(1000);
        writer.execute("BEGIN").unwrap();
        for id in 0..ROWS {
            let sql = format!("INSERT INTO a__t VALUES({id},'old {text}',0)");
            writer.execute(sql).unwrap();
        }
        writer.execute("COMMIT").unwrap();
        rows(&writer, "PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        writer
            .execute(format!("UPDATE a__t SET v='new {text}'"))
            .unwrap();
        crash(&path, &root.path().join("image.db"));
        let mut length = std::fs::metadata(log(&path)).unwrap().len() as usize;
        let commits = (0..victims).map(|victim| {
            let id = 2 * ROWS + victim;
            let sql = format!("INSERT INTO a__t VALUES({id},'more',0)");
            writer.execute(sql).unwrap();
            let bytes = std::fs::read(log(&path)).unwrap();
            let commit = bytes[length..].to_vec();
            length = bytes.len();
            commit
        });
        let commits = commits.collect();
        Self { root, commits }
    }

    /// The database before the next writer comes, and a connection to it.
    fn survivor(&self, name: &str) -> (std::path::PathBuf, Arc<Database>, Arc<Connection>) {
        let path = self.root.path().join(name);
        crash(&self.root.path().join("image.db"), &path);
        let database = open(&path, OpenFlags::default(), true).unwrap();
        let connection = database.connect().unwrap();
        connection.wal_auto_actions_disable();
        (path, database, connection)
    }
}

fn log(path: &Path) -> String {
    format!("{}-wal", path.display())
}

fn append(path: &Path, bytes: &[u8]) {
    let mut file = std::fs::File::options()
        .append(true)
        .open(log(path))
        .unwrap();
    std::io::Write::write_all(&mut file, bytes).unwrap();
}

/// Another process that opens the file, runs `sql`, and ends.
fn join(path: &Path, sql: &str) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "joining_process"])
        .env("TURSO_FACTS_JOIN", path)
        .env("TURSO_FACTS_SQL", sql)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// Not a test: what `join` runs.
#[test]
fn joining_process() {
    if let Some(path) = std::env::var_os("TURSO_FACTS_JOIN") {
        let database = open(Path::new(&path), OpenFlags::default(), true).unwrap();
        let connection = database.connect().unwrap();
        connection.wal_auto_actions_disable();
        let sql = std::env::var("TURSO_FACTS_SQL").unwrap();
        if !sql.is_empty() {
            connection.execute(sql).unwrap();
        }
    }
}

/// Until the index is complete, a transaction that is reading misses pages
/// that are only in the log, and gets older ones from the database file.
#[test]
fn canary_a_process_that_joins_makes_readers_miss_the_log() {
    let killed = Killed::new(40);
    let (path, _database, reader) = killed.survivor("b.db");
    reader.execute("PRAGMA cache_size=10").unwrap();
    let read = |id: usize| {
        let sql = format!("SELECT substr(v,1,3) FROM a__t WHERE id={id}");
        cell(&reader, &sql)
    };
    for commit in &killed.commits {
        reader.execute("BEGIN").unwrap();
        assert_eq!(read(0), "new");
        append(&path, commit);
        let mut other = join(&path, "");
        let (mut id, mut wrong) = (0, 0);
        while other.try_wait().unwrap().is_none() {
            id = (id + 1009) % ROWS;
            wrong += usize::from(read(id) == "old");
        }
        reader.execute("ROLLBACK").unwrap();
        if wrong > 0 {
            return;
        }
    }
    panic!("the fault is gone");
}

/// If the process that joins is killed as well, the index stays incomplete.
/// The next checkpoint copies what is in the index and throws the log away:
/// everything else that was committed since the last checkpoint is gone, and
/// the integrity check finds nothing wrong.
#[test]
fn canary_a_half_built_index_loses_what_was_committed() {
    // The number of entries, and the last committed frame (Turso 0.8.4).
    let index = |path: &Path| {
        use std::os::unix::fs::FileExt as _;
        let mut bytes = [0; 24];
        std::fs::File::open(format!("{}-tshm", path.display()))
            .unwrap()
            .read_exact_at(&mut bytes, 40)
            .unwrap();
        let entries = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        let committed = u64::from_ne_bytes(bytes[16..].try_into().unwrap());
        (u64::from(entries), committed)
    };
    let killed = Killed::new(1);
    for attempt in 0..40 {
        let (path, _database, survivor) = killed.survivor(&format!("c{attempt}.db"));
        let whole = "SELECT count(*) FROM a__t WHERE v LIKE 'new%'";
        assert_eq!(cell(&survivor, whole), ROWS.to_string());
        append(&path, &killed.commits[0]);
        let (before, _) = index(&path);
        let mut other = join(&path, "");
        while index(&path).0 >= before && other.try_wait().unwrap().is_none() {}
        other.kill().unwrap();
        other.wait().unwrap();
        let (entries, committed) = index(&path);
        if entries >= committed {
            continue;
        }
        // What the next writer does after a kill, in `turns::clean_up`.
        for sql in [
            "BEGIN IMMEDIATE",
            "ROLLBACK",
            "PRAGMA wal_checkpoint(TRUNCATE)",
        ] {
            rows(&survivor, sql).unwrap();
        }
        assert_eq!(cell(&survivor, "PRAGMA integrity_check"), "ok");
        assert_ne!(
            cell(&survivor, whole),
            ROWS.to_string(),
            "the fault is gone"
        );
        return;
    }
    panic!("the fault is gone");
}

/// The async wrapper runs a whole statement inside one poll, so a timeout
/// around it interrupts nothing. When that changes, `src/engine.rs` can use
/// the wrapper instead of `turso::core`.
#[test]
fn canary_a_timeout_around_the_wrapper_interrupts_nothing() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let elapsed = runtime.block_on(async {
        let database = turso::Builder::new_local(":memory:").build().await.unwrap();
        let connection = database.connect().unwrap();
        let long = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1000000) \
                    SELECT count(*) FROM n";
        let started = Instant::now();
        let limit = Duration::from_millis(10);
        let _ = tokio::time::timeout(limit, async {
            let mut rows = connection.query(long, ()).await.unwrap();
            rows.next().await.unwrap().is_some()
        })
        .await;
        started.elapsed()
    });
    assert!(
        elapsed > Duration::from_millis(60),
        "the fault is gone: {elapsed:?}"
    );
}

/// In the normal mode, which a file for one namespace uses, there is no shared
/// index of the log. What a killed writer leaves, half a large transaction or a
/// whole one, does not stop the next one, and nothing that was committed is
/// missing.
#[test]
fn in_the_normal_mode_a_killed_large_write_is_no_trouble() {
    for (spill, committed) in [("ON", false), ("ON", true), ("OFF", false), ("OFF", true)] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("a.db");
        let (_database, connection) = filled(&path, 100, false);
        connection.execute("PRAGMA cache_size=-1024").unwrap();
        connection
            .execute(format!("PRAGMA cache_spill={spill}"))
            .unwrap();
        let log = || {
            std::fs::metadata(root.path().join("a.db-wal"))
                .unwrap()
                .len()
        };
        let before = log();
        connection.execute("BEGIN IMMEDIATE").unwrap();
        let body = "y".repeat(16 << 10);
        for index in 1000..1256 {
            let sql = format!("INSERT INTO a__t VALUES({index},'{body}',0)");
            connection.execute(sql).unwrap();
        }
        if committed {
            connection.execute("COMMIT").unwrap();
        } else {
            assert_eq!(log() > before, spill == "ON", "what was to be tried");
        }
        let image = root.path().join("b.db");
        crash(&path, &image);
        for id in 5000..5003 {
            let database = open(&image, OpenFlags::default(), false).unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(format!("INSERT INTO a__t VALUES({id},'next',0)"))
                .unwrap();
            assert_eq!(cell(&connection, "PRAGMA integrity_check"), "ok");
            let count = |which: &str| {
                let sql = format!("SELECT count(*) FROM a__t WHERE id {which}");
                cell(&connection, &sql)
            };
            assert_eq!(count("< 100"), "100");
            let expected = if committed { "256" } else { "0" };
            assert_eq!(count("BETWEEN 1000 AND 1255"), expected);
            assert_eq!(count(">= 5000"), (id - 4999).to_string());
        }
    }
}

/// The lock of the normal mode belongs to the process and not to the handle: it
/// is gone as soon as the process closes any handle of the same file. So
/// `Layout::protect` in `src/files.rs` does not open a file that the engine has
/// open.
#[test]
fn closing_any_handle_drops_the_engines_lock() {
    use std::os::unix::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.db");
    let (_database, _connection) = filled(&path, 1, false);
    // `1: POSIX ADVISORY WRITE <process> <device>:<inode> 0 EOF`
    let inode = format!(":{}", std::fs::metadata(&path).unwrap().ino());
    let own = std::process::id().to_string();
    let locked = || {
        let locks = std::fs::read_to_string("/proc/locks").unwrap();
        locks.lines().any(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            parts[1] == "POSIX" && parts[4] == own && parts[5].ends_with(&inode)
        })
    };
    assert!(locked());
    std::fs::metadata(&path).unwrap();
    assert!(locked(), "looking is harmless");
    drop(std::fs::File::open(&path).unwrap());
    assert!(!locked(), "opening and closing is not");
}

/// What was deleted stays in the file until something else happens to be written
/// over it, and 0.8.4 has no `secure_delete`. To overwrite a value with one as long
/// first is not enough: parts of long ones are left. Only a new file is rid of
/// them. When `DELETE` clears what it frees, say so in DECISIONS.md.
#[test]
fn canary_deleted_contents_stay_in_the_file() {
    for length in [300, 20_000] {
        for overwrite in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("a.db");
            let database = open(&path, OpenFlags::default(), false).unwrap();
            let connection = database.connect().unwrap();
            let run = |sql: &str| drop(rows(&connection, sql).unwrap());
            run("CREATE TABLE a__t(id INTEGER PRIMARY KEY, v TEXT NOT NULL) STRICT");
            run("BEGIN IMMEDIATE");
            for index in 0..200 {
                let text = "wiped".repeat(length / 5);
                run(&format!("INSERT INTO a__t VALUES({index},'{text}')"));
            }
            run("COMMIT");
            run("PRAGMA wal_checkpoint(TRUNCATE)");
            let held = |path: &Path| {
                let bytes = std::fs::read(path).unwrap();
                bytes
                    .windows(10)
                    .filter(|part| part == b"wipedwiped")
                    .count()
            };
            assert!(held(&path) > 0);
            run("BEGIN IMMEDIATE");
            if overwrite {
                run("UPDATE a__t SET v = replace(v, 'wiped', '-----')");
            }
            run("DELETE FROM a__t");
            run("COMMIT");
            run("PRAGMA wal_checkpoint(TRUNCATE)");
            let left = held(&path) > 0;
            assert_eq!(left, !overwrite || length > 4096, "{length} {overwrite}");
        }
    }
}
