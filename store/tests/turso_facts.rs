//! What this crate relies on in Turso 0.8.3, checked on the bare engine. When
//! the engine is upgraded, this says first what has changed.
use std::{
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
        writer.execute("INSERT INTO a__t VALUES(-1,'uncommitted',0)").unwrap();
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
        assert!(copied.execute("DELETE FROM a__t").is_err(), "it was opened read-only");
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
            assert!(!sound(&bad), "page {page} filled with {fill:#x} went unnoticed");
        }
    }
    let mut flipped = good.clone();
    let value = flipped.windows(8).position(|part| part == b"xxxxxxxx").unwrap();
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
    assert!(ended && started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    drop(statement);
    if !connection.get_auto_commit() {
        connection.execute("ROLLBACK").unwrap();
    }
    assert_eq!(cell(&connection, "SELECT count(*) FROM a__log"), "1");
}
