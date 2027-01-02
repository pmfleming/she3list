//! Requirement 6 (snapshots and restore) and the file rules of requirement 1.
mod common;
use common::*;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Files, NotDone, Overflow, Problem, Request, Store, Unavailable, Waiting, Why, WriteError, sql,
    testing::{Fault, Faults, damage_file},
};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn main_file(root: &Path) -> PathBuf {
    common::main_file(root, "alpha")
}

/// Fill the database so that its middle page belongs to a table.
async fn fill(ready: &store::Ready, tag: &str) {
    let rows = (0..400)
        .map(|index| {
            let body = format!("{tag} {index} {}", "x".repeat(200));
            sql!("INSERT INTO alpha__notes(body) VALUES (?1)", body)
        })
        .collect();
    ready.write(rows).await.unwrap();
}

async fn count(ready: &store::Ready, tag: &str) -> i64 {
    let count = "SELECT count(*) FROM alpha__notes WHERE body LIKE ?1";
    let rows = ready.query(sql!(count, format!("{tag} %"))).await.unwrap();
    rows[0].integer(0).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_database_is_set_aside_and_the_snapshot_restored() {
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path());
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    fill(&handle, "kept").await;
    let snapshot = store.snapshot().await;
    let snapshot_path = snapshot.result.expect("snapshot");
    fill(&handle, "later").await;
    assert!(store.shutdown(SOON).await);
    fold(&main);
    damage_file(&main).unwrap();
    let damaged = std::fs::read(&main).unwrap();

    let store = start(root.path(), alpha());
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(
        (count(&handle, "kept").await, count(&handle, "later").await),
        (400, 0)
    );
    let record = store.health().last_recovery.expect("a report");
    let taken = taken(&snapshot_path, "alpha");
    // What was lost: everything between the snapshot and the last write.
    assert_eq!(record.restored_from_ms, Some(taken));
    assert!(record.last_write_ms > record.restored_from_ms, "{record:?}");
    assert!(record.bad_snapshots.is_empty() && !record.reason.is_empty());
    // The damaged file is all there, under another name; the snapshot stays.
    assert_eq!(std::fs::read(&record.moved_aside[0]).unwrap(), damaged);
    assert!(store.health().set_aside.contains(&record.moved_aside[0]));
    assert!(snapshot_path.exists());
    add(&handle, "alpha", "and on it goes").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_newest_snapshot_is_passed_over() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    fill(&handle, "first").await;
    store.snapshot().await.result.unwrap();
    fill(&handle, "second").await;
    let newest = store.snapshot().await.result.unwrap();
    assert!(store.shutdown(SOON).await);
    fold(&main_file(root.path()));
    damage_file(&main_file(root.path())).unwrap();
    damage_file(&newest).unwrap();

    let store = start(root.path(), alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!((found.bad_snapshots, newest.exists()), (1, true));
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(
        (
            count(&handle, "first").await,
            count(&handle, "second").await
        ),
        (400, 0)
    );
    let record = store.health().last_recovery.unwrap();
    assert_eq!(record.bad_snapshots.len(), 1);
    assert!(record.bad_snapshots[0].exists() && !newest.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_empty_or_foreign_file_is_replaced_from_the_snapshot() {
    for case in ["missing", "empty", "garbage", "only the log left"] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "one").await.unwrap();
        store.snapshot().await.result.unwrap();
        assert!(store.shutdown(SOON).await);
        fold(&main);
        match case {
            "missing" => {
                for suffix in ["", "-wal", "-tshm"] {
                    let _ = std::fs::remove_file(format!("{}{suffix}", main.display()));
                }
            }
            "empty" => std::fs::write(&main, "").unwrap(),
            "garbage" => std::fs::write(&main, "not a database".repeat(1000)).unwrap(),
            _ => std::fs::remove_file(&main).unwrap(),
        }
        let store = start(root.path(), alpha());
        let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
        assert_eq!(bodies(&handle, "alpha").await, ["one"], "{case}");
        assert!(store.health().last_recovery.is_some(), "{case}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_started_empty_says_so() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    add(&ready(&store, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    assert!(
        store.health().last_recovery.is_none(),
        "a first start is no recovery"
    );
    assert!(store.shutdown(SOON).await);
    std::fs::write(main_file(root.path()), "not a database".repeat(1000)).unwrap();
    let store = start(root.path(), alpha());
    let handle = choose(&store, "alpha", Request::StartEmpty).await;
    assert!(bodies(&handle, "alpha").await.is_empty());
    let record = store.health().last_recovery.unwrap();
    assert_eq!(record.restored_from_ms, None);
    assert_eq!(record.chosen, Some(Request::StartEmpty));
    assert!(!record.moved_aside.is_empty());
}

/// A newer store's file is not damage. It stays where it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_of_a_newer_store_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path());
    let store = start(root.path(), alpha());
    ready(&store, "alpha").await;
    assert!(store.shutdown(SOON).await);
    fold(&main);
    {
        use std::os::unix::fs::FileExt;
        // `user_version` is at offset 60 of the header.
        let file = std::fs::OpenOptions::new().write(true).open(&main).unwrap();
        file.write_all_at(&99_u32.to_be_bytes(), 60).unwrap();
    }
    let before = std::fs::read(&main).unwrap();
    let store = start(root.path(), alpha());
    until("it is reported", || {
        store.health().detail.contains("newer version")
    })
    .await;
    assert!(store.namespace("alpha").ready().is_err());
    assert!(store.shutdown(SOON).await);
    assert_eq!(std::fs::read(&main).unwrap(), before);
}

/// Damage met while running: the store closes, checks, and either asks or finds
/// a false alarm. Neither needs a restart.
#[tokio::test(flavor = "multi_thread")]
async fn damage_at_run_time_is_judged_by_a_check() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let store = Store::start(config(root.path()).with_faults(&faults), alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    faults.once(Fault::Damage);
    let error = add(&handle, "alpha", "two").await.unwrap_err();
    assert!(matches!(error, WriteError::Failed(_)), "{error:?}");
    // The one who is told of the damage is not told that the store is ready
    // before the file has been checked.
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert!(store.health().set_aside.is_empty(), "the file was sound");
    assert!(
        !root
            .path()
            .join(format!("{}.recover", stem("alpha")))
            .exists()
    );

    // Deleted under the running process: restored without a restart.
    store.snapshot().await.result.unwrap();
    std::fs::remove_file(main_file(root.path())).unwrap();
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    let record = store.health().last_recovery.expect("a report");
    assert!(record.restored_from_ms.is_some());
}

/// A process that keeps crying wolf gives up instead of stopping the others
/// for ever. If the file is its own, there is nobody to stop, and the person can
/// choose what to do about it.
#[tokio::test(flavor = "multi_thread")]
async fn endless_false_alarms_end() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let store = Store::start(config(root.path()).with_faults(&faults), alpha());
    faults.always(Fault::Damage);
    // Three times the file is checked, found sound and opened again.
    for alarm in 1..=4 {
        let handle = ready(&store, "alpha").await;
        let error = add(&handle, "alpha", "x").await.unwrap_err();
        assert!(matches!(error, WriteError::Failed(_)), "{alarm}: {error:?}");
    }
    until("it gives up", || {
        store.health().detail.contains("does not confirm")
    })
    .await;
    assert!(store.namespace("alpha").ready().is_err());
    let other = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
    add(&ready(&other, "beta").await, "beta", "unaffected")
        .await
        .unwrap();
    faults.clear();
    if files() == Files::Shared {
        assert_eq!(store.namespace("alpha").broken(), None);
        return;
    }
    let found = broken(&store, "alpha").await;
    assert_eq!((found.problem, found.snapshot_ms), (Problem::Unclear, None));
    let handle = choose(&store, "alpha", Request::TryAgain).await;
    add(&handle, "alpha", "sound after all").await.unwrap();
    assert!(store.health().set_aside.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_private_and_links_are_refused() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    add(&ready(&store, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    for entry in std::fs::read_dir(root.path()).unwrap() {
        let entry = entry.unwrap();
        let mode = entry.metadata().unwrap().mode() & 0o777;
        assert!(
            mode == 0o600 || mode == 0o700,
            "{:?} {mode:o}",
            entry.file_name()
        );
    }
    assert!(store.shutdown(SOON).await);
    let main = main_file(root.path());
    let real = root.path().join("real");
    std::fs::rename(&main, &real).unwrap();
    std::os::unix::fs::symlink(&real, &main).unwrap();
    let before = std::fs::read(&real).unwrap();
    let store = start(root.path(), alpha());
    until("it is refused", || {
        !store.health().detail.is_empty() && !store.health().open
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(store.namespace("alpha").ready().is_err());
    assert_eq!(
        std::fs::read(&real).unwrap(),
        before,
        "never written through a link"
    );
    assert!(
        std::fs::symlink_metadata(&main).unwrap().is_symlink(),
        "left in place"
    );
}

/// A sound database with one committed row that a snapshot has, and one that
/// only the live file has, or rather its log: the process was killed.
async fn worth_keeping(root: &Path) -> Vec<u8> {
    let store = start(root, alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "in the snapshot").await.unwrap();
    store.snapshot().await.result.unwrap();
    add(&handle, "alpha", "only in the live file")
        .await
        .unwrap();
    end_as_if_killed(store, &main_file(root)).await;
    std::fs::read(main_file(root)).unwrap()
}

const KEPT: [&str; 2] = ["in the snapshot", "only in the live file"];

/// An engine panic, or an error that goes away, is no reason to replace the
/// database: not in the check, and not when it is opened for use.
#[tokio::test(flavor = "multi_thread")]
async fn a_fault_that_goes_away_costs_nothing() {
    for (fault, times) in [
        (Fault::CheckPanics, 1),
        (Fault::CheckPanics, 2),
        (Fault::CheckErrs, 1),
        (Fault::OpenPanics, 1),
        (Fault::OpenPanics, 2),
        // One full round of attempts fails, then the file is checked again.
        (Fault::OpenPanics, 4),
    ] {
        let root = tempfile::tempdir().unwrap();
        worth_keeping(root.path()).await;
        let before = std::fs::metadata(main_file(root.path())).unwrap().ino();
        let faults = Faults::default();
        for _ in 0..times {
            faults.once(fault);
        }
        let store = Store::start(config(root.path()).with_faults(&faults), alpha());
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, KEPT, "{fault:?}");
        add(&handle, "alpha", "and on it goes").await.unwrap();
        let health = store.health();
        assert!(health.last_recovery.is_none(), "{fault:?} {health:?}");
        assert!(health.set_aside.is_empty(), "{fault:?} {health:?}");
        let after = std::fs::metadata(main_file(root.path())).unwrap().ino();
        assert_eq!(before, after, "{fault:?}: the same file");
    }
}

/// If the engine panics every time, nobody knows whether the file is sound.
/// Then there is no store, and the file stays exactly as it is.
#[tokio::test(flavor = "multi_thread")]
async fn while_the_engine_panics_the_file_is_left_alone() {
    for fault in [Fault::CheckPanics, Fault::OpenPanics] {
        let root = tempfile::tempdir().unwrap();
        let before = worth_keeping(root.path()).await;
        let faults = Faults::default();
        faults.always(fault);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha());
        until("it is reported", || {
            store.health().detail.contains("the engine panicked")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let health = store.health();
        assert!(!health.open && store.namespace("alpha").ready().is_err());
        assert!(health.last_recovery.is_none() && health.set_aside.is_empty());
        // The person may give it up. Nobody else does.
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Unclear);
        assert!(found.offers(Request::RestoreSnapshot), "{found:?}");
        if fault == Fault::CheckPanics {
            assert_eq!(std::fs::read(main_file(root.path())).unwrap(), before);
        }
        faults.clear();
        assert_eq!(bodies(&ready(&store, "alpha").await, "alpha").await, KEPT);
        assert!(store.health().last_recovery.is_none());
    }
}

/// A set that was moved aside opens as it was, with the rows that are only in
/// its log.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_set_aside_still_has_its_log() {
    let root = tempfile::tempdir().unwrap();
    worth_keeping(root.path()).await;
    // Damage has to be found twice before a file is replaced.
    let faults = Faults::default();
    faults.once(Fault::CheckErrs);
    faults.once(Fault::CheckErrs);
    let store = Store::start(config(root.path()).with_faults(&faults), alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::Damaged);
    // Whoever asks for it has the file checked once more.
    faults.once(Fault::CheckErrs);
    faults.once(Fault::CheckErrs);
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, KEPT[..1]);
    let moved = store.health().last_recovery.unwrap().moved_aside;
    let log = format!("{}-wal", moved[0].display());
    assert!(moved.contains(&PathBuf::from(&log)), "{moved:?}");

    // Look at a copy, once with its log and once without.
    let copy = root.path().join("copy.db");
    let rows = |with_log: bool| {
        use turso::core::{Database, OpenOptions, SqliteDialect, UnixIO};
        std::fs::copy(&moved[0], &copy).unwrap();
        let copied_log = root.path().join("copy.db-wal");
        let _ = std::fs::remove_file(&copied_log);
        if with_log {
            std::fs::copy(&log, copied_log).unwrap();
        }
        let io = std::sync::Arc::new(UnixIO::new().unwrap());
        let options = OpenOptions::new(std::sync::Arc::new(SqliteDialect));
        let database = Database::open(io, copy.to_str().unwrap(), options).unwrap();
        let connection = database.connect().unwrap();
        let mut query = connection
            .prepare("SELECT body FROM alpha__notes ORDER BY id")
            .ok()?;
        let rows = query.run_collect_rows().unwrap();
        Some(
            rows.iter()
                .map(|row| row[0].to_string())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(rows(true).unwrap(), KEPT);
    assert_ne!(rows(false).unwrap_or_default(), KEPT, "the log mattered");
}

/// Many reads at once, long ones among them, while others write and take
/// snapshots. No connection may be made while another one is reading.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reads_writes_and_snapshots_overlap() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    fill(&handle, "kept").await;
    let reader = || {
        store.reader(store::ReadOnly {
            name: "alpha",
            identity: "alpha",
            versions: 1..=1,
        })
    };
    let long = "SELECT count(*) FROM alpha__notes a, alpha__notes b WHERE a.body < b.body";
    let mut reads = Vec::new();
    for _ in 0..8 {
        let reader = reader();
        reads.push(tokio::spawn(async move {
            for _ in 0..5 {
                reader.query(sql!(long)).await.expect("read");
                // This one fails, and its connection is used again.
                let wrong = reader.query(sql!("SELECT nothing FROM alpha__notes"));
                assert!(matches!(wrong.await, Err(store::ReadError::Failed(_))));
            }
        }));
    }
    for number in 0..5 {
        add(&handle, "alpha", &format!("while reading {number}"))
            .await
            .unwrap();
        store.snapshot().await.result.unwrap();
    }
    for read in reads {
        read.await.unwrap();
    }
    assert!(store.health().open);
}

/// The process may die in the middle of a recovery. The next one finishes it,
/// and its report still says what was lost and where the rejected files are.
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_recovery_is_finished_and_reported() {
    for fault in [Fault::RecoveryPanicsHalfway, Fault::RecoveryPanicsAtTheEnd] {
        for deaths in [1, 3] {
            let root = tempfile::tempdir().unwrap();
            worth_keeping(root.path()).await;
            let main = main_file(root.path());
            let written = std::fs::metadata(&main).unwrap().modified().unwrap();
            std::fs::write(&main, "damaged".repeat(2000)).unwrap();
            let faults = Faults::default();
            for _ in 0..deaths {
                faults.once(fault);
            }
            let store = Store::start(config(root.path()).with_faults(&faults), alpha());
            let found = broken(&store, "alpha").await;
            let namespace = store.namespace("alpha");
            let done = namespace.recover(found.found_ms, Request::RestoreSnapshot);
            assert!(matches!(done.await, Err(store::NotDone::Unavailable(_))));
            // It was chosen once, and is finished without another question.
            let handle = ready(&store, "alpha").await;
            assert_eq!(bodies(&handle, "alpha").await, KEPT[..1], "{fault:?}");
            let record = store.health().last_recovery.expect("a report");
            assert!(record.restored_from_ms.is_some(), "{fault:?} {record:?}");
            let written = written.duration_since(std::time::UNIX_EPOCH).unwrap();
            assert!(record.last_write_ms >= Some(written.as_millis() as i64));
            assert!(!record.reason.contains("missing"), "{record:?}");
            let set_aside = store.health().set_aside;
            assert!(set_aside.contains(&record.moved_aside[0]), "{record:?}");
            assert_eq!(
                std::fs::read(&record.moved_aside[0]).unwrap(),
                "damaged".repeat(2000).as_bytes()
            );
            let begun = root.path().join(format!("{}.recovering", stem("alpha")));
            assert!(!begun.exists());
        }
    }
}

/// A snapshot is of one moment, although transactions are committed and the log
/// is emptied while it is taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_is_of_one_moment() {
    let root = tempfile::tempdir().unwrap();
    let tables = "CREATE TABLE pair__first(id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;
                  CREATE TABLE pair__second(id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;";
    let mut pair = store::Registration::new("pair", "pair", Overflow::Refuse).migration(tables);
    for table in ["pair__first", "pair__second"] {
        pair = pair.limit(store::TableLimit::RefuseBeyond {
            table,
            max_rows: 100_000,
        });
    }
    let mut config = config(root.path());
    config.snapshots_kept = 100;
    // The first write has 9 MB.
    let store = Store::start(config, vec![pair.large_writes()]);
    let handle = ready(&store, "pair").await;
    let both = |count: usize| -> Vec<store::Statement> {
        let text = "x".repeat(3000);
        ["pair__first", "pair__second"]
            .iter()
            .flat_map(|table| {
                let insert = format!("INSERT INTO {table}(body) VALUES (?1)");
                std::iter::repeat_n(sql!(insert, text.clone()), count)
            })
            .collect()
    };
    handle.write(both(1500)).await.unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writing = tokio::spawn({
        let (stop, handle, one) = (stop.clone(), handle.clone(), both(20));
        async move {
            let mut count = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                handle.write(one.clone()).await.unwrap();
                count += 1;
            }
            count
        }
    });
    for _ in 0..12 {
        store.snapshot().await.result.unwrap();
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(writing.await.unwrap() > 20);
    assert!(store.shutdown(SOON).await);
    let taken = snapshots(root.path(), "pair");
    assert_eq!(taken.len(), 12);
    for path in taken {
        let counts = counts(&path, ["pair__first", "pair__second"]);
        assert_eq!(counts[0], counts[1], "{}", path.display());
    }
}

/// How many rows the tables of a finished snapshot have, by the bare engine.
fn counts(path: &std::path::Path, tables: [&str; 2]) -> [i64; 2] {
    use turso::core::{Database, OpenOptions, SqliteDialect, UnixIO};
    let options = OpenOptions::new(std::sync::Arc::new(SqliteDialect));
    let io = std::sync::Arc::new(UnixIO::new().unwrap());
    let database = Database::open(io, path.to_str().unwrap(), options).unwrap();
    let connection = database.connect().unwrap();
    tables.map(|table| {
        let count = connection.prepare(format!("SELECT count(*) FROM {table}"));
        let rows = count.unwrap().run_collect_rows().unwrap();
        rows[0][0].as_int().unwrap()
    })
}

/// A process was killed when it had moved a bad snapshot aside and had not yet
/// said so. The next one says it, whatever is chosen.
#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_that_was_moved_is_in_the_report() {
    for request in [Request::RestoreSnapshot, Request::StartEmpty] {
        let root = tempfile::tempdir().unwrap();
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "one").await.unwrap();
        for _ in 0..2 {
            store.snapshot().await.result.unwrap();
        }
        assert!(store.shutdown(SOON).await);
        let newest = snapshots(root.path(), "alpha").into_iter().max().unwrap();
        let beside = |end: &str| PathBuf::from(format!("{}{end}", newest.display()));
        let (marker, moved) = (beside(".moving"), beside(".unreadable-5"));
        std::fs::write(&marker, "stamp=5\n").unwrap();
        std::fs::rename(&newest, &moved).unwrap();
        std::fs::write(main_file(root.path()), "no database".repeat(1000)).unwrap();
        let store = start(root.path(), alpha());
        choose(&store, "alpha", request).await;
        let record = store.health().last_recovery.unwrap();
        assert_eq!(record.bad_snapshots, [moved], "{request:?}");
        assert!(!marker.exists());
    }
}

/// The same, but then the sound file is put back, so the recovery ends without
/// an entry in its report. The next one, much later, has nothing to do with it.
/// Earlier versions left the note about the move without the report.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_is_over_is_not_in_a_later_report() {
    for reported in [true, false] {
        a_move_that_is_over(reported).await;
    }
}

async fn a_move_that_is_over(reported: bool) {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    for _ in 0..2 {
        store.snapshot().await.result.unwrap();
    }
    assert!(store.shutdown(SOON).await);
    let newest = snapshots(root.path(), "alpha").into_iter().max().unwrap();
    let beside = |end: &str| PathBuf::from(format!("{}{end}", newest.display()));
    std::fs::write(beside(".moving"), "stamp=5\n").unwrap();
    std::fs::rename(&newest, beside(".unreadable-5")).unwrap();
    let begun = root.path().join(format!("{}.recovering", stem("alpha")));
    if reported {
        std::fs::write(&begun, "at_ms=5\nreason=damaged\nchosen=restore\n").unwrap();
    }

    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert!(!begun.exists() && store.health().last_recovery.is_none());
    assert!(store.shutdown(SOON).await);

    std::fs::write(main_file(root.path()), "no database".repeat(1000)).unwrap();
    let store = start(root.path(), alpha());
    choose(&store, "alpha", Request::RestoreSnapshot).await;
    let record = store.health().last_recovery.unwrap();
    assert_eq!(record.bad_snapshots, [] as [PathBuf; 0]);
    assert!(beside(".unreadable-5").exists() && !beside(".moving").exists());
}

/// A service can tell that its namespace was opened anew, also if it never saw
/// it gone. Ordinary work does not look like that.
#[tokio::test(flavor = "multi_thread")]
async fn every_opening_has_a_number() {
    let test = test_store(alpha());
    let store = &test.store;
    let first = ready(store, "alpha").await;
    assert_eq!(first.opening(), 1);
    add(&first, "alpha", "one").await.unwrap();
    add(&first, "alpha", "one").await.unwrap_err();
    assert_eq!(ready(store, "alpha").await.opening(), 1);
    let later = |number: u64| {
        until("it is opened again", move || {
            let ready = store.namespace("alpha").ready();
            ready.is_ok_and(|ready| ready.opening() == number)
        })
    };
    // The same database.
    store.request_check("a look").unwrap();
    later(2).await;
    // After an uncertain write.
    test.faults.once(Fault::CommitUnheard);
    let handle = ready(store, "alpha").await;
    let uncertain = add(&handle, "alpha", "three").await;
    assert!(matches!(uncertain, Err(store::WriteError::Uncertain(_))));
    store.namespace("alpha").reopen();
    later(3).await;
    // The fence is gone, and the handle from before it is not good again.
    let refused = add(&handle, "alpha", "four").await;
    assert!(matches!(refused, Err(store::WriteError::Unavailable(_))));
    // Another database, that somebody has put there.
    test.break_database("alpha").await;
    choose(store, "alpha", Request::StartEmpty).await;
    later(4).await;
    assert_eq!(store.health().namespaces[0].openings, 4);
    assert_eq!(first.opening(), 1);
}

/// A service has read its rows, the database goes and comes back as another
/// one, and nobody has noticed. What it writes, asks or begins with the handle
/// from before is refused, so that nothing it remembers gets into a database
/// that it has not read.
#[tokio::test(flavor = "multi_thread")]
async fn a_handle_is_for_one_opening() {
    let test = test_store(alpha());
    let store = &test.store;
    let kept = ready(store, "alpha").await;
    add(&kept, "alpha", "one").await.unwrap();
    test.break_database("alpha").await;
    choose(store, "alpha", Request::StartEmpty).await;

    let insert = || vec![sql!("INSERT INTO alpha__notes(body) VALUES ('two')")];
    let refused = [
        kept.write(insert()).await.map(drop).err(),
        kept.submit(insert()).err(),
        kept.transaction().await.map(drop).err(),
    ];
    for error in refused {
        let Some(store::WriteError::Unavailable(error)) = error else {
            panic!("{error:?}");
        };
        let reopened = store::Why::Waiting(store::Waiting::Reopening);
        assert_eq!(error.why, reopened, "{error}");
        assert!(error.detail.contains("ready()"), "{error}");
    }
    let read = kept.query(sql!("SELECT body FROM alpha__notes")).await;
    assert!(matches!(read, Err(store::ReadError::Unavailable(_))));
    let next = ready(store, "alpha").await;
    assert_eq!(next.opening(), kept.opening() + 1);
    assert!(bodies(&next, "alpha").await.is_empty());
    add(&next, "alpha", "two").await.unwrap();
}

/// What can become of the database file while the store has it open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Deleted,
    /// Something that is no database has its name.
    Garbage,
    /// A sound backup has its name.
    Backup,
}

/// Whoever puts a file there removes the log of the old one first. The answer is
/// what the new file holds.
fn meet(main: &Path, fate: Fate, backup: &[u8]) -> Option<Vec<u8>> {
    let _ = std::fs::remove_file(format!("{}-wal", main.display()));
    let contents = match fate {
        Fate::Deleted => {
            std::fs::remove_file(main).unwrap();
            return None;
        }
        Fate::Garbage => "not a database".repeat(1000).into_bytes(),
        Fate::Backup => backup.to_vec(),
    };
    let other = main.with_extension("other");
    std::fs::write(&other, &contents).unwrap();
    std::fs::rename(other, main).unwrap();
    Some(contents)
}

/// The file is replaced between two changes, long before the store looks at it by
/// itself. The second change is refused and not confirmed, because it would be
/// lost. The caller hears what everybody hears when the store has looked, the
/// state is the same as then, and the other file is not touched.
#[tokio::test(flavor = "multi_thread")]
async fn no_change_is_confirmed_once_the_file_was_replaced() {
    let backup = {
        let root = tempfile::tempdir().unwrap();
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "from the backup").await.unwrap();
        assert!(store.shutdown(SOON).await);
        fold(&main_file(root.path()));
        std::fs::read(main_file(root.path())).unwrap()
    };
    let refused = || {
        Err(WriteError::Unavailable(Unavailable {
            why: Why::Waiting(Waiting::Recovery),
            detail: "the database file was deleted or replaced".into(),
        }))
    };
    for fate in [Fate::Deleted, Fate::Garbage, Fate::Backup] {
        let mut problems = Vec::new();
        for way in ["write", "transaction", "the store's own look"] {
            let case = format!("{fate:?}, {way}");
            let root = tempfile::tempdir().unwrap();
            let mut config = config(root.path());
            if way != "the store's own look" {
                config.poll = Duration::from_secs(600);
            }
            let store = Store::start(config, alpha());
            let handle = ready(&store, "alpha").await;
            add(&handle, "alpha", "before").await.unwrap();
            let main = main_file(root.path());
            let theirs = meet(&main, fate, &backup);
            let insert = sql!("INSERT INTO alpha__notes(body) VALUES ('lost')");
            match way {
                "write" => {
                    let written = handle.write(vec![insert]).await.map(drop);
                    assert_eq!(written, refused(), "{case}");
                }
                "transaction" => {
                    let mut transaction = handle.transaction().await.unwrap();
                    assert_eq!(transaction.execute(insert).await, Ok(1), "{case}");
                    let committed = transaction.commit().await.map(drop);
                    assert_eq!(committed, refused(), "{case}");
                }
                _ => {}
            }
            if fate == Fate::Backup {
                // It is sound, so it is opened, for whoever reads it anew.
                let namespace = store.namespace("alpha");
                until("the backup is open", || {
                    let now = namespace.ready();
                    now.is_ok_and(|now| now.opening() != handle.opening())
                })
                .await;
                let now = namespace.ready().unwrap();
                assert_eq!(bodies(&now, "alpha").await, ["from the backup"], "{case}");
                add(&now, "alpha", "after").await.unwrap();
            } else {
                let found = broken(&store, "alpha").await;
                problems.push((found.problem, found.detail));
                assert_eq!(std::fs::read(&main).ok(), theirs, "{case}");
            }
            let old = add(&handle, "alpha", "from memory").await;
            assert!(matches!(old, Err(WriteError::Unavailable(_))), "{case}");
            let counts = store.health().namespaces[0].counts;
            assert_eq!(counts.uncertain, 0, "{case}");
        }
        assert!(problems.iter().all(|problem| *problem == problems[0]));
    }
}

/// The file is replaced when the store has looked for the last time and sends the
/// `COMMIT`. That succeeds, in a file that has no name any more, so nobody is told
/// that it did.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_whose_file_is_replaced_during_the_commit_is_uncertain() {
    for interactive in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let faults = Faults::default();
        let mut config = config(root.path()).with_faults(&faults);
        config.poll = Duration::from_secs(600);
        let store = Store::start(config, alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "before").await.unwrap();
        let main = main_file(root.path());
        let garbage = "not a database".repeat(1000).into_bytes();
        std::fs::write(format!("{}.other", main.display()), &garbage).unwrap();
        faults.once(Fault::ReplaceWhileCommitting);
        let insert = sql!("INSERT INTO alpha__notes(body) VALUES ('lost')");
        let written = if interactive {
            let mut transaction = handle.transaction().await.unwrap();
            transaction.execute(insert).await.unwrap();
            transaction.commit().await
        } else {
            handle.write(vec![insert]).await
        };
        let error = written.expect_err("it is not in the database");
        assert!(matches!(error, WriteError::Uncertain(_)), "{error:?}");
        let namespace = store.namespace("alpha");
        let why = namespace.ready().err().map(|error| error.why);
        assert_eq!(why, Some(Why::Fenced));
        // The log of the first file lies beside the other one. What that is worth by itself is
        // seen only without that log, and is another question.
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog, "{}", found.detail);
        let answered = answer(&store, "alpha", found.found_ms, Request::StartEmpty).await;
        assert!(
            matches!(answered, Err(NotDone::StillBroken(_))),
            "{answered:?}"
        );
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Damaged, "{}", found.detail);
        assert_eq!(std::fs::read(&main).unwrap(), garbage);
        let handle = choose(&store, "alpha", Request::StartEmpty).await;
        assert!(bodies(&handle, "alpha").await.is_empty());
    }
}

/// What can become of the log while the store has the database open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LogFate {
    Deleted,
    /// An empty file has its name.
    Empty,
    /// One with contents, which nobody of the store has written.
    Strange,
}

fn meddle(log: &Path, fate: LogFate) {
    let contents = match fate {
        LogFate::Deleted => return std::fs::remove_file(log).unwrap(),
        LogFate::Empty => String::new(),
        LogFate::Strange => "not a log".repeat(1000),
    };
    let other = log.with_extension("other");
    std::fs::write(&other, contents).unwrap();
    std::fs::rename(other, log).unwrap();
}

/// Somebody deletes or replaces the log between two changes. The engine would go on
/// writing into the one that has no name any more, and all of it would be lost at the
/// end. So the next change is refused. What was confirmed before is there all the
/// same: in a file of its own the store saves it into the database, which it still
/// can. In the shared file it cannot tell whether that is the same database, so a
/// person hears that changes are missing.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_confirmed_outlives_the_log() {
    for fate in [LogFate::Deleted, LogFate::Empty, LogFate::Strange] {
        for way in ["write", "transaction", "the store's own look", "the end"] {
            let case = format!("{fate:?}, {way}");
            let root = tempfile::tempdir().unwrap();
            let mut slow = config(root.path());
            if way != "the store's own look" {
                slow.poll = Duration::from_secs(600);
            }
            let mut store = Store::start(slow, alpha());
            let handle = ready(&store, "alpha").await;
            for body in ["one", "two"] {
                add(&handle, "alpha", body).await.unwrap();
            }
            let main = main_file(root.path());
            let log = PathBuf::from(format!("{}-wal", main.display()));
            meddle(&log, fate);
            let insert = sql!("INSERT INTO alpha__notes(body) VALUES ('refused')");
            let refused = || {
                Err(WriteError::Unavailable(Unavailable {
                    why: Why::Waiting(Waiting::Recovery),
                    detail: "the log of the database was deleted or replaced".into(),
                }))
            };
            match way {
                "write" => {
                    let written = handle.write(vec![insert]).await.map(drop);
                    assert_eq!(written, refused(), "{case}");
                }
                "transaction" => {
                    let mut transaction = handle.transaction().await.unwrap();
                    assert_eq!(transaction.execute(insert).await, Ok(1), "{case}");
                    let committed = transaction.commit().await.map(drop);
                    assert_eq!(committed, refused(), "{case}");
                }
                "the end" => {
                    assert!(store.shutdown(SOON).await);
                    store = start(root.path(), alpha());
                }
                _ => {}
            }
            let namespace = store.namespace("alpha");
            let saved = files() == Files::PerNamespace;
            if !saved || fate == LogFate::Strange {
                let found = broken(&store, "alpha").await;
                let problem = if fate == LogFate::Strange {
                    Problem::ForeignLog
                } else {
                    Problem::MissingLog
                };
                assert_eq!(found.problem, problem, "{case}");
                assert!(found.detail.contains("-wal"), "{case}: {}", found.detail);
            }
            if fate == LogFate::Strange {
                // It was not touched, and it does not belong to this database.
                let theirs = "not a log".repeat(1000);
                assert!(std::fs::read(&log).unwrap() == theirs.as_bytes(), "{case}");
                std::fs::remove_file(&log).unwrap();
            }
            let now = if saved {
                until(&format!("{case}: it is open again"), || {
                    let now = namespace.ready();
                    now.is_ok_and(|now| now.opening() != handle.opening() || way == "the end")
                })
                .await;
                namespace.ready().unwrap()
            } else {
                // Without the log it says the same again, until somebody knows it.
                until("it asks about the missing log", || {
                    let found = namespace.broken();
                    found.is_some_and(|found| found.problem == Problem::MissingLog)
                })
                .await;
                choose(&store, "alpha", Request::TryAgain).await
            };
            let there: &[&str] = if saved { &["one", "two"] } else { &[] };
            assert_eq!(bodies(&now, "alpha").await, there, "{case}");
            add(&now, "alpha", "after").await.unwrap();
            assert!(store.shutdown(SOON).await);
            let store = start(root.path(), alpha());
            let now = ready(&store, "alpha").await;
            let there = [there, &["after"]].concat();
            assert_eq!(bodies(&now, "alpha").await, there, "{case}, later");
            assert_eq!(store.health().namespaces[0].counts.uncertain, 0, "{case}");
        }
    }
}

/// The log is deleted when the store has looked for the last time and sends the
/// `COMMIT`. That succeeds, in a log that has no name any more, so nobody is told that
/// it did. In a file of its own it is there afterwards, because the store saves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_whose_log_is_deleted_during_the_commit_is_uncertain() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let mut config = config(root.path()).with_faults(&faults);
    config.poll = Duration::from_secs(600);
    let store = Store::start(config, alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "before").await.unwrap();
    faults.once(Fault::DeleteLogWhileCommitting);
    let error = add(&handle, "alpha", "during").await;
    let error = error.expect_err("its log has no name any more");
    assert!(matches!(error, WriteError::Uncertain(_)), "{error:?}");
    let namespace = store.namespace("alpha");
    let why = namespace.ready().err().map(|error| error.why);
    assert_eq!(why, Some(Why::Fenced));
    if files() == Files::PerNamespace {
        until("it was opened again", || store.health().open).await;
        namespace.reopen();
        let now = ready(&store, "alpha").await;
        assert_eq!(bodies(&now, "alpha").await, ["before", "during"]);
    } else {
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::MissingLog, "{}", found.detail);
    }
}

/// The process was killed, and its log is deleted before the next start. What was
/// only there is lost, and no check finds that out: the database is sound, and older.
/// So a person is asked, and hears what is missing. After an orderly end there is
/// nothing in the log, and nobody is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_is_missing_after_a_kill_is_a_loss() {
    for answer_with in [
        Request::TryAgain,
        Request::RestoreSnapshot,
        Request::StartEmpty,
    ] {
        let root = tempfile::tempdir().unwrap();
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "in the snapshot").await.unwrap();
        store.snapshot().await.result.unwrap();
        add(&handle, "alpha", "only in the log").await.unwrap();
        let main = main_file(root.path());
        let log = PathBuf::from(format!("{}-wal", main.display()));
        end_as_if_killed(store, &main).await;
        std::fs::remove_file(&log).unwrap();
        // Also at the next start, and whoever looks again by himself finds the same.
        for _ in 0..2 {
            let store = start(root.path(), alpha());
            let found = broken(&store, "alpha").await;
            assert_eq!(found.problem, Problem::MissingLog);
            assert!(found.detail.contains("missing"), "{}", found.detail);
            assert!(found.offers(Request::RestoreSnapshot));
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(store.namespace("alpha").broken().is_some());
            assert!(store.shutdown(SOON).await);
        }
        let store = start(root.path(), alpha());
        let now = choose(&store, "alpha", answer_with).await;
        let there: &[&str] = match answer_with {
            Request::RestoreSnapshot => &["in the snapshot"],
            _ => &[],
        };
        assert_eq!(bodies(&now, "alpha").await, there, "{answer_with:?}");
        add(&now, "alpha", "after").await.unwrap();
        assert!(store.shutdown(SOON).await);
        // It is known now.
        if files() == Files::PerNamespace {
            std::fs::remove_file(&log).unwrap();
        }
        let store = start(root.path(), alpha());
        let now = ready(&store, "alpha").await;
        let there = [there, &["after"]].concat();
        assert_eq!(bodies(&now, "alpha").await, there, "{answer_with:?}");
    }
}

/// That only the log is missing is said of a database that a check has found sound. If the
/// check finds damage, or the engine fails on it, that is the problem: whoever goes on without
/// the log by himself must not do it with such a file.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_log_is_not_named_if_the_database_itself_is_in_doubt() {
    for (fault, problem) in [
        (Fault::CheckErrs, Problem::Damaged),
        (Fault::CheckPanics, Problem::Unclear),
    ] {
        let (root, log) = killed().await;
        std::fs::remove_file(&log).unwrap();
        let faults = Faults::default();
        faults.always(fault);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha());
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, problem, "{}", found.detail);
        if problem == Problem::Unclear {
            // The store looks again by itself, and the engine does not fail any more.
            faults.clear();
            until("the log is what is left to ask about", || {
                let found = store.namespace("alpha").broken();
                found.is_some_and(|found| found.problem == Problem::MissingLog)
            })
            .await;
        }
    }
}

/// The log was only moved away, and comes back while the store asks. The store finds that out
/// by itself, and nothing is lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_log_that_comes_back_is_read() {
    let (root, log) = killed().await;
    let away = root.path().join("away");
    std::fs::rename(&log, &away).unwrap();
    let store = start(root.path(), alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::MissingLog);
    std::fs::rename(&away, &log).unwrap();
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["only in the log"]);
}

/// A database whose process was killed, and its log, with the only change in it.
async fn killed() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "only in the log").await.unwrap();
    let main = main_file(root.path());
    let log = PathBuf::from(format!("{}-wal", main.display()));
    end_as_if_killed(store, &main).await;
    (root, log)
}
