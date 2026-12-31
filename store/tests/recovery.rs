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
    let handle = ready_again(&store).await;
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
    assert_eq!(bodies(&ready_again(&store).await, "alpha").await, ["one"]);
}

async fn ready_again(store: &Store) -> store::Ready {
    // The first look may still see the state from before the alarm.
    tokio::time::sleep(Duration::from_millis(100)).await;
    ready(store, "alpha").await
}

/// A process that keeps crying wolf gives up instead of stopping the others
/// for ever.
#[tokio::test(flavor = "multi_thread")]
async fn endless_false_alarms_end() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let store = Store::start(quick_config(root.path()).with_faults(&faults), alpha());
    faults.always(Fault::Damage);
    for _ in 0..200 {
        if store.health().detail.contains("does not confirm") {
            break;
        }
        if let Ok(handle) = store.namespace("alpha").ready() {
            let _ = add(&handle, "alpha", "x").await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        store.health().detail.contains("does not confirm"),
        "{:?}",
        store.health()
    );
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
