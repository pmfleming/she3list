//! Requirement 6 (snapshots and restore) and the file rules of requirement 1.
mod common;
use common::*;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Overflow, Store, WriteError, sql,
    testing::{Fault, Faults, damage_file, quick_config},
};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn main_file(root: &Path) -> PathBuf {
    root.join("she3list.db")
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

/// Fold the log into the database, so that damage to the file is damage to
/// the data.
fn fold(path: &Path) {
    use turso::core::{Database, DatabaseOpts, OpenOptions, SqliteDialect, UnixIO};
    let options = OpenOptions::new(std::sync::Arc::new(SqliteDialect))
        .db_opts(DatabaseOpts::new().with_multiprocess_wal(true));
    let io = std::sync::Arc::new(UnixIO::new().unwrap());
    let database = Database::open(io, path.to_str().unwrap(), options).unwrap();
    let connection = database.connect().unwrap();
    connection
        .prepare("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap()
        .run_collect_rows()
        .unwrap();
    assert_eq!(
        std::fs::metadata(format!("{}-wal", path.display()))
            .unwrap()
            .len(),
        0
    );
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
    let handle = ready(&store, "alpha").await;
    assert_eq!(
        (count(&handle, "kept").await, count(&handle, "later").await),
        (400, 0)
    );
    let record = store.health().last_recovery.expect("a report");
    let taken: i64 = {
        let name = snapshot_path.file_stem().unwrap().to_str().unwrap();
        name.strip_prefix("she3list-").unwrap().parse().unwrap()
    };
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
    let handle = ready(&store, "alpha").await;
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
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, ["one"], "{case}");
        assert!(store.health().last_recovery.is_some(), "{case}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_snapshot_the_database_starts_empty_and_says_so() {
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
    assert!(
        bodies(&ready(&store, "alpha").await, "alpha")
            .await
            .is_empty()
    );
    let record = store.health().last_recovery.unwrap();
    assert_eq!(record.restored_from_ms, None);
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

/// Damage met while running: the store closes, checks, and either restores or
/// finds a false alarm. Neither needs a restart.
#[tokio::test(flavor = "multi_thread")]
async fn damage_at_run_time_is_judged_by_a_check() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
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
    assert!(!root.path().join("she3list.recover").exists());

    // Deleted under the running process: restored without a restart.
    store.snapshot().await.result.unwrap();
    std::fs::remove_file(main_file(root.path())).unwrap();
    until("a recovery", || {
        store
            .health()
            .last_recovery
            .is_some_and(|record| record.restored_from_ms.is_some())
    })
    .await;
    assert_eq!(
        bodies(&ready(&store, "alpha").await, "alpha").await,
        ["one"]
    );
}

/// A process that keeps crying wolf gives up instead of stopping the others
/// for ever.
#[tokio::test(flavor = "multi_thread")]
async fn endless_false_alarms_end() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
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
}

#[tokio::test(flavor = "multi_thread")]
async fn snapshots_are_periodic_limited_and_verified() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let mut config = quick_config(root.path()).with_faults(&faults);
    config.snapshot_interval = Some(Duration::from_millis(200));
    config.snapshots_kept = 2;
    // Two processes' worth of stores: together they keep the interval.
    let stores = [
        Store::start(config.clone(), alpha()),
        Store::start(config, vec![notes("beta", Overflow::Refuse)]),
    ];
    add(&ready(&stores[0], "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let list = || -> Vec<PathBuf> {
        std::fs::read_dir(root.path().join("snapshots"))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|end| end == "db"))
            .filter(|path| !path.ends_with("partial.db"))
            .collect()
    };
    let mut seen = std::collections::BTreeSet::new();
    until("several rounds", || {
        let now = list();
        assert!(now.len() <= 3, "{now:?}");
        seen.extend(now);
        seen.len() >= 5
    })
    .await;
    let stamps: Vec<i64> = seen
        .iter()
        .map(|path| {
            let name = path.file_stem().unwrap().to_str().unwrap();
            name.strip_prefix("she3list-").unwrap().parse().unwrap()
        })
        .collect();
    assert!(
        stamps.windows(2).all(|pair| pair[1] - pair[0] >= 200),
        "{stamps:?}"
    );

    // A snapshot that fails its check never gets a name, and is reported.
    faults.always(Fault::DamageSnapshot);
    let record = stores[0].snapshot().await;
    assert!(record.result.is_err(), "{record:?}");
    until("the failure is visible to every process", || {
        stores[1]
            .health()
            .last_snapshot
            .is_some_and(|last| last.result.is_err())
    })
    .await;
    faults.clear();
    let record = stores[1].snapshot().await;
    let path = record.result.unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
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
/// only the live file has.
async fn worth_keeping(root: &Path) -> Vec<u8> {
    let store = start(root, alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "in the snapshot").await.unwrap();
    store.snapshot().await.result.unwrap();
    add(&handle, "alpha", "only in the live file")
        .await
        .unwrap();
    assert!(store.shutdown(SOON).await);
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
        let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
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
        let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
        until("it is reported", || {
            store.health().detail.contains("the engine panicked")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let health = store.health();
        assert!(!health.open && store.namespace("alpha").ready().is_err());
        assert!(health.last_recovery.is_none() && health.set_aside.is_empty());
        if fault == Fault::CheckPanics {
            assert_eq!(std::fs::read(main_file(root.path())).unwrap(), before);
        }
        faults.clear();
        assert_eq!(bodies(&ready(&store, "alpha").await, "alpha").await, KEPT);
        assert!(store.health().last_recovery.is_none());
    }
}

/// A process that cannot join the others asks for a check a few times. After
/// that it gives up, and the others keep their database.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_cannot_join_does_not_disturb_for_ever() {
    let root = tempfile::tempdir().unwrap();
    let first = start(root.path(), alpha());
    add(&ready(&first, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let faults = Faults::default();
    faults.once(Fault::OpenPanics);
    let beta = || vec![notes("beta", Overflow::Refuse)];
    let second = Store::start(quick_config(root.path()).with_faults(&faults), beta());
    add(&ready(&second, "beta").await, "beta", "joined")
        .await
        .unwrap();
    assert!(first.health().open, "nobody was disturbed");
    assert!(second.shutdown(SOON).await);

    faults.always(Fault::OpenPanics);
    let second = Store::start(quick_config(root.path()).with_faults(&faults), beta());
    // When the first process closes the file, the second may be the one that
    // opens it alone; that attempt fails as well and disturbs nobody.
    until("it gives up", || {
        second.health().detail.contains("does not confirm")
    })
    .await;
    // Nobody raises an alarm any more. The first process takes the last one
    // back when it has the file again.
    let marker = root.path().join("she3list.recover");
    until("the first has the file again", || {
        !marker.exists() && first.health().open
    })
    .await;
    let handle = ready(&first, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert!(first.health().last_recovery.is_none());
    assert!(first.health().set_aside.is_empty());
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
    let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
    let handle = ready(&store, "alpha").await;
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
