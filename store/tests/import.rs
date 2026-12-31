//! Requirement 8: taking over `nm-daemon`'s real log schema, with made-up rows.
mod common;
use common::*;
use std::{path::Path, sync::Arc};
use store::{
    Import, ImportError, ImportTable, Overflow, Registration, TableLimit, sql, testing::TestStore,
};
use turso::core::{Connection, Database, DatabaseOpts, OpenOptions, SqliteDialect, UnixIO};

/// From `nm-daemon/src/log_store.rs`: "nmlg", version 1.
const OLD_APPLICATION_ID: i64 = 0x6e6d_6c67;
const OLD_SCHEMA: &str = "CREATE TABLE logs (\
  id INTEGER PRIMARY KEY, timestamp_ms INTEGER NOT NULL, \
  run_ms INTEGER NOT NULL, level INTEGER NOT NULL, \
  target TEXT NOT NULL, message TEXT NOT NULL, fields TEXT NOT NULL) STRICT; \
  CREATE INDEX logs_timestamp ON logs(timestamp_ms);";

/// Open the way the daemon does, with the multi-process log.
fn daemon(path: &Path) -> Arc<Connection> {
    let options = OpenOptions::new(Arc::new(SqliteDialect))
        .db_opts(DatabaseOpts::new().with_multiprocess_wal(true));
    let io = Arc::new(UnixIO::new().unwrap());
    Database::open(io, path.to_str().unwrap(), options)
        .unwrap()
        .connect()
        .unwrap()
}

fn write_old(path: &Path, rows: std::ops::Range<i64>) {
    let connection = daemon(path);
    if rows.start == 0 {
        connection.prepare_execute_batch(OLD_SCHEMA).unwrap();
        connection
            .execute(format!("PRAGMA application_id={OLD_APPLICATION_ID}"))
            .unwrap();
        connection.execute("PRAGMA user_version=1").unwrap();
    }
    connection.execute("BEGIN").unwrap();
    for id in rows {
        connection
            .execute(format!(
                "INSERT INTO logs(timestamp_ms,run_ms,level,target,message,fields) \
                 VALUES ({}, 1000, 3, 'example::target', 'event {id}', '{{\"n\":{id}}}')",
                2_000 + id
            ))
            .unwrap();
    }
    connection.execute("COMMIT").unwrap();
}

fn registration() -> Registration {
    Registration::new("nmlog", "nm-daemon/logs", Overflow::DropOldest)
        .migration(
            "CREATE TABLE nmlog__logs (
               id INTEGER PRIMARY KEY, timestamp_ms INTEGER NOT NULL,
               run_ms INTEGER NOT NULL, level INTEGER NOT NULL,
               target TEXT NOT NULL, message TEXT NOT NULL, fields TEXT NOT NULL) STRICT;
             CREATE INDEX nmlog__logs_timestamp ON nmlog__logs(timestamp_ms);",
        )
        .limit(TableLimit::KeepNewest {
            table: "nmlog__logs",
            order_by: "timestamp_ms",
            max_rows: 200_000,
            max_age: None,
        })
}

fn import(source: &Path) -> Import {
    Import {
        name: "nm-daemon/logs-turso-v1.db",
        source: source.to_owned(),
        application_id: OLD_APPLICATION_ID,
        user_version: 1,
        tables: vec![ImportTable {
            select: "SELECT timestamp_ms,run_ms,level,target,message,fields FROM logs ORDER BY id",
            insert: "INSERT INTO nmlog__logs(timestamp_ms,run_ms,level,target,message,fields) \
                     VALUES (?1,?2,?3,?4,?5,?6)",
        }],
    }
}

fn contents(directory: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            (name, std::fs::read(entry.path()).unwrap())
        })
        .collect();
    all.sort();
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_database_is_imported_once_and_left_untouched() {
    let old = tempfile::tempdir().unwrap();
    let source = old.path().join("logs.db");
    write_old(&source, 0..500);
    // The last rows are in the log only, as after a crash.
    assert!(std::fs::metadata(old.path().join("logs.db-wal")).unwrap().len() > 0);
    std::fs::write(old.path().join("logs.db.lock"), "").unwrap();
    let before = contents(old.path());

    let test = TestStore::new(vec![registration()]);
    let logs = ready(&test.store, "nmlog").await;
    let first = logs.import(import(&source)).await.unwrap();
    assert_eq!((first.rows, first.already_done), (500, false));
    let again = logs.import(import(&source)).await.unwrap();
    assert_eq!((again.rows, again.already_done), (500, true));
    let rows = logs
        .query(sql!("SELECT count(*), min(message), max(timestamp_ms), max(fields) FROM nmlog__logs"))
        .await
        .unwrap();
    assert_eq!(rows[0].integer(0), Some(500));
    assert_eq!(rows[0].text(1), Some("event 0"));
    assert_eq!(rows[0].integer(2), Some(2_499));
    assert_eq!(rows[0].text(3), Some("{\"n\":9}"));
    assert_eq!(contents(old.path()), before, "the old files changed");
    // The daemon ran once more after a rollback; the import stays done.
    write_old(&source, 500..510);
    assert!(logs.import(import(&source)).await.unwrap().already_done);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_import_leaves_nothing_behind_and_can_be_repeated() {
    let old = tempfile::tempdir().unwrap();
    let source = old.path().join("logs.db");
    write_old(&source, 0..50);
    let test = TestStore::new(vec![registration()]);
    let logs = ready(&test.store, "nmlog").await;
    let count = async || {
        let rows = logs.query(sql!("SELECT count(*) FROM nmlog__logs")).await.unwrap();
        rows[0].integer(0).unwrap()
    };

    let mut half = import(&source);
    half.tables.push(ImportTable {
        select: "SELECT NULL",
        insert: "INSERT INTO nmlog__logs(timestamp_ms) VALUES (?1)",
    });
    assert!(matches!(logs.import(half).await, Err(ImportError::Write(_))));
    assert_eq!(count().await, 0);

    let mut other = import(&source);
    other.user_version = 2;
    assert!(matches!(logs.import(other).await, Err(ImportError::Source(_))));

    // While the old daemon runs, its file is not read.
    let lock = std::fs::File::create(old.path().join("logs.db.lock")).unwrap();
    lock.try_lock().unwrap();
    assert_eq!(logs.import(import(&source)).await, Err(ImportError::SourceInUse));
    lock.unlock().unwrap();

    assert_eq!(logs.import(import(&source)).await.unwrap().rows, 50);
    assert_eq!(count().await, 50);
    let left = test.store.health();
    assert!(left.namespaces[0].detail.is_empty(), "{left:?}");
}
