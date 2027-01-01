//! What only the shared file does: several processes, or here several stores, on
//! one database.
mod common;
use common::*;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Overflow, Problem, ReadError, ReadOnly, Request, SnapshotRecord, State, Store, Trouble,
    Waiting, Why, sql,
    testing::{Fault, Faults, damage_file},
};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn health(store: &Store, name: &str) -> store::NamespaceHealth {
    let all = store.health().namespaces;
    all.into_iter().find(|one| one.name == name).expect(name)
}

/// The interval is ten hours, and the snapshots say by their names when they were
/// taken. So the test makes them older instead of waiting, and it does not
/// matter how long anything takes.
#[tokio::test(flavor = "multi_thread")]
async fn snapshots_are_periodic_limited_and_verified() {
    const INTERVAL: i64 = 10 * 60 * 60 * 1000;
    let root = tempfile::tempdir().unwrap();
    let mut config = common::config(root.path());
    config.snapshot_interval = Some(Duration::from_millis(INTERVAL.unsigned_abs()));
    config.snapshots_kept = 2;
    // Two processes' worth of stores: together they keep the interval.
    let stores = [
        Store::start(config.clone(), alpha()),
        Store::start(config, vec![notes("beta", Overflow::Refuse)]),
    ];
    add(&ready(&stores[0], "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let list = || {
        let mut all = snapshots(root.path(), "alpha");
        all.sort();
        all
    };
    let last = || stores[0].health().last_snapshot;
    // As if the latest attempt had been made so much earlier. How it reads then, so
    // that the next one is told from it, also if both have failed.
    let attempt_earlier = |by: i64| {
        let record = root.path().join("snapshots/last-attempt");
        let text = std::fs::read_to_string(&record).unwrap();
        let (at_ms, rest) = text.split_once('\n').unwrap();
        let at_ms: i64 = at_ms
            .strip_prefix("attempted_ms=")
            .unwrap()
            .parse()
            .unwrap();
        let draft = root.path().join("draft");
        let ended = last().unwrap();
        std::fs::write(&draft, format!("attempted_ms={}\n{rest}", at_ms - by)).unwrap();
        std::fs::rename(draft, record).unwrap();
        Some(SnapshotRecord {
            attempted_ms: at_ms - by,
            ..ended
        })
    };
    // The newest one last: until then nothing is due.
    let taken_earlier = |by: i64| {
        for path in list() {
            let earlier = format!("she3list-{:013}.db", taken(&path, "alpha") - by);
            std::fs::rename(&path, path.with_file_name(earlier)).unwrap();
        }
    };
    // The latest attempt that this test knows of. The next one is waited for, whatever
    // becomes of it: if the first one fails and nobody notices, it takes ten minutes.
    let mut seen = None;
    for round in 0..5 {
        // One attempt may fail while the other store is in the way. The next one
        // is due after ten minutes.
        for attempt in 0.. {
            assert!(attempt < 20, "{:?}", last());
            let mut ended = None;
            until("a snapshot is taken", || {
                ended = last();
                ended != seen
            })
            .await;
            if ended.unwrap().result.is_ok() {
                break;
            }
            seen = attempt_earlier(INTERVAL);
        }
        let now = list();
        assert_eq!(now.len(), 2.min(round + 1), "{now:?}");
        // Nine tenths of the interval are not enough, although both stores look
        // every 50 ms and nothing else speaks against it.
        seen = attempt_earlier(INTERVAL);
        taken_earlier(INTERVAL / 10 * 9);
        let early = list();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(list(), early, "too early");
        taken_earlier(INTERVAL / 10);
    }

    // A snapshot that fails its check never gets a name, and is reported. Once,
    // and none in between: a process that raises several false alarms gives up.
    for store in stores {
        assert!(store.shutdown(SOON).await);
    }
    let faults = Faults::default();
    let config = common::config(root.path()).with_faults(&faults);
    let stores = [
        Store::start(config.clone(), alpha()),
        Store::start(config, vec![notes("beta", Overflow::Refuse)]),
    ];
    ready(&stores[0], "alpha").await;
    ready(&stores[1], "beta").await;
    faults.once(Fault::DamageSnapshot);
    let record = stores[0].snapshot().await;
    assert!(record.result.is_err(), "{record:?}");
    until("the failure is visible to every process", || {
        stores[1]
            .health()
            .last_snapshot
            .is_some_and(|last| last.result.is_err())
    })
    .await;
    let record = stores[1].snapshot().await;
    let path = record
        .result
        .unwrap_or_else(|error| panic!("{error}: {:?}", stores[1].health()));
    assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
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
    let second = Store::start(config(root.path()).with_faults(&faults), beta());
    add(&ready(&second, "beta").await, "beta", "joined")
        .await
        .unwrap();
    assert!(first.health().open, "nobody was disturbed");
    assert!(second.shutdown(SOON).await);

    faults.always(Fault::OpenPanics);
    let second = Store::start(config(root.path()).with_faults(&faults), beta());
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

#[tokio::test]
async fn one_writing_owner_and_any_number_of_readers() {
    let root = tempfile::tempdir().unwrap();
    let owner = start(root.path(), vec![notes("alpha", Overflow::Refuse)]);
    add(&ready(&owner, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let other = start(
        root.path(),
        vec![
            notes("alpha", Overflow::Refuse),
            notes("beta", Overflow::Refuse),
        ],
    );
    ready(&other, "beta").await;
    assert_eq!(
        other.namespace("alpha").state(),
        Some(State::Waiting(store::Waiting::OwnedElsewhere))
    );
    let wanted = |identity, versions| ReadOnly {
        name: "alpha",
        identity,
        versions,
    };
    let reader = other.reader(wanted("alpha", 1..=1));
    let all = || sql!("SELECT body FROM alpha__notes");
    assert_eq!(reader.query(all()).await.unwrap()[0].text(0), Some("one"));
    assert!(matches!(
        reader.query(sql!("DELETE FROM alpha__notes")).await,
        Err(ReadError::NotAllowed(_))
    ));
    assert!(matches!(
        reader.query(sql!("SELECT body FROM beta__notes")).await,
        Err(ReadError::NotAllowed(_))
    ));
    assert_eq!(
        other.reader(wanted("alpha", 2..=3)).query(all()).await,
        Err(ReadError::SchemaVersion { found: 1 })
    );
    assert_eq!(
        other.reader(wanted("someone", 1..=1)).query(all()).await,
        Err(ReadError::NoSuchNamespace("alpha".into()))
    );
    // When the owner goes, the other takes over by itself.
    assert!(owner.shutdown(SOON).await);
    let alpha = ready(&other, "alpha").await;
    add(&alpha, "alpha", "two").await.unwrap();
    assert_eq!(bodies(&alpha, "alpha").await, ["one", "two"]);
}

/// One namespace keeps its queue full the whole time. Every write of the other
/// overtakes the flood: exactly one turn of the flood comes before it, the one
/// that is due. As long as the other has a transaction open, nothing else is
/// written, so what is counted between two of them does not depend on how fast
/// anything is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_flood_does_not_starve_the_others() {
    let mut first = notes("alpha", Overflow::DropOldest);
    // Every queued write is synced by itself, which can take 20 ms on a busy disk.
    first.queue.jobs = 256;
    let mut second = notes("beta", Overflow::Refuse);
    second.transaction_limit = Duration::from_secs(60);
    let root = tempfile::tempdir().unwrap();
    let mut config = common::config(root.path());
    config.busy_wait = Duration::from_secs(120);
    let store = Store::start(config, vec![first, second]);
    let (alpha, beta) = (ready(&store, "alpha").await, ready(&store, "beta").await);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flood = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let mut sent = 0_u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let body = format!("flood {sent}");
                let insert = "INSERT INTO alpha__notes(body) VALUES (?1)";
                alpha.submit(vec![sql!(insert, body)]).expect("submit");
                sent += 1;
            }
            sent
        }
    });
    until("the flood fills the queue", || {
        health(&store, "alpha").counts.dropped > 0
    })
    .await;
    const STARVED: &str = "the flood goes first for ever";
    let turn = tokio::time::timeout(SOON, beta.transaction()).await;
    let mut open = turn.expect(STARVED).unwrap();
    for index in 0..20 {
        let insert = "INSERT INTO beta__notes(body) VALUES (?1)";
        let body = format!("note {index}");
        open.execute(sql!(insert, body)).await.unwrap();
        let before = health(&store, "alpha");
        assert!(before.queued > 100, "the flood paused");
        // In the queue before this one ends.
        let mut next = Box::pin(beta.transaction());
        tokio::select! {
            biased;
            _ = &mut next => panic!("two transactions at once"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(health(&store, "beta").queued, 1);
        open.commit().await.unwrap();
        let turn = tokio::time::timeout(SOON, next).await;
        open = turn.expect(STARVED).unwrap();
        let during = health(&store, "alpha").counts.committed - before.counts.committed;
        assert_eq!(during, 1, "flood writes came first");
    }
    open.rollback().await.unwrap();
    let state = health(&store, "alpha");
    assert_eq!(state.state, State::Degraded(Trouble::DroppingWrites));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let sent = flood.join().unwrap();
    until("the queue drains", || health(&store, "alpha").queued == 0).await;
    until("it recovers", || health(&store, "alpha").state == State::Ok).await;
    let counts = health(&store, "alpha").counts;
    assert_eq!(counts.committed + counts.dropped, sent, "{counts:?}");
    assert_eq!(bodies(&beta, "beta").await.len(), 20);
}

#[tokio::test(flavor = "multi_thread")]
async fn processes_with_different_engines_do_not_share_the_file() {
    let root = tempfile::tempdir().unwrap();
    let old = start(root.path(), alpha());
    add(&ready(&old, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    // As if the running process had been built with an earlier engine.
    let record = root.path().join("she3list.engine");
    std::fs::write(&record, "version=0.7.0\n").unwrap();
    let new = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
    until("it is refused", || new.health().detail.contains("Turso")).await;
    let error = new.namespace("beta").ready().err().unwrap();
    assert_eq!(error.why, Why::Waiting(Waiting::OtherEngine));
    assert!(error.detail.contains("Turso 0.7.0") && error.detail.contains(new.health().engine));
    // The one that was there first is not disturbed.
    add(&ready(&old, "alpha").await, "alpha", "two")
        .await
        .unwrap();
    // Once it has ended, the other copies the database and goes on.
    assert!(old.shutdown(SOON).await);
    add(&ready(&new, "beta").await, "beta", "three")
        .await
        .unwrap();
    let mut copies = snapshots(root.path(), "alpha");
    copies.retain(|path| path.to_string_lossy().contains("before-turso"));
    assert_eq!(copies.len(), 1);
}

/// A process without a namespace of its own keeps the file open and reads.
#[tokio::test]
async fn a_process_that_only_reads_stays() {
    let root = tempfile::tempdir().unwrap();
    let owner = start(root.path(), alpha());
    let handle = ready(&owner, "alpha").await;
    let guest = start(root.path(), Vec::new());
    until("it is open", || guest.health().open).await;
    let reader = guest.reader(ReadOnly {
        name: "alpha",
        identity: "alpha",
        versions: 1..=1,
    });
    for count in 1..=20 {
        add(&handle, "alpha", &count.to_string()).await.unwrap();
        let rows = reader.query(sql!("SELECT count(*) FROM alpha__notes"));
        assert_eq!(rows.await.unwrap()[0].integer(0), Some(count));
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(guest.health().open, "{:?}", guest.health());
    }
}

/// A second store in the same process on the shared file is refused, although
/// it has another namespace, until the first one has ended.
#[tokio::test(flavor = "multi_thread")]
async fn one_process_has_one_store_on_the_shared_file() {
    let root = tempfile::tempdir().unwrap();
    // What a daemon has: the settings for tests let more pass.
    let start = |name| {
        let mut config = store::StoreConfig::new(root.path());
        config.files = store::Files::Shared;
        (config.retry, config.snapshot_interval) = (Duration::from_millis(50), None);
        Store::start(config, vec![notes(name, Overflow::Refuse)])
    };
    let first = start("alpha");
    let alpha = ready(&first, "alpha").await;
    let second = start("beta");
    until("it is refused", || {
        second.health().detail.contains("in another store")
    })
    .await;
    let error = second.namespace("beta").ready().err().unwrap();
    assert_eq!(error.why, Why::Waiting(Waiting::Unavailable));
    add(&alpha, "alpha", "one").await.unwrap();
    assert!(first.shutdown(SOON).await);
    let beta = ready(&second, "beta").await;
    add(&beta, "beta", "two").await.unwrap();
}

const THEIRS: &str = "of the file that came in between";

fn both() -> Vec<store::Registration> {
    vec![
        notes("alpha", Overflow::Refuse),
        notes("beta", Overflow::Refuse),
    ]
}

/// Another database for both namespaces, in one file beside the store's.
/// Damaged, it is one that the engine opens without complaint.
async fn another(root: &Path, damaged: bool) -> PathBuf {
    let elsewhere = tempfile::tempdir().unwrap();
    let store = start(elsewhere.path(), both());
    let handle = ready(&store, "beta").await;
    let rows = (0..300).map(|index| {
        let text = format!("{THEIRS} {index} {}", "x".repeat(300));
        sql!("INSERT INTO beta__notes(body) VALUES (?1)", text)
    });
    handle.write(rows.collect()).await.unwrap();
    ready(&store, "alpha").await;
    assert!(store.shutdown(SOON).await);
    let main = main_file(elsewhere.path(), "alpha");
    fold(&main);
    if damaged {
        damage_file(&main).unwrap();
    }
    let other = root.join("she3list.db.other");
    std::fs::copy(main, &other).unwrap();
    other
}

/// The shared file is replaced during a write whose outcome nobody hears. That
/// makes the store close and open the file, before it has looked at it. What a
/// service of another namespace remembers is not about this database, so its
/// handle ends, and so does what it has queued.
#[tokio::test(flavor = "multi_thread")]
async fn a_handle_ends_when_another_file_is_opened() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let mut config = config(root.path()).with_faults(&faults);
    config.poll = Duration::from_secs(60);
    let store = Store::start(config, both());
    let alpha = ready(&store, "alpha").await;
    let beta = ready(&store, "beta").await;
    add(&beta, "beta", "the old one").await.unwrap();
    another(root.path(), false).await;
    faults.once(Fault::DeleteLogWhileCommitting);
    faults.once(Fault::ReplaceWhileCommitting);
    faults.once(Fault::CommitUnheard);
    assert!(add(&alpha, "alpha", "unheard").await.is_err());
    let namespace = store.namespace("beta");
    until("it is open again", || {
        namespace
            .ready()
            .is_ok_and(|now| now.opening() != beta.opening())
    })
    .await;
    assert!(add(&beta, "beta", "from memory").await.is_err());
    let now = namespace.ready().unwrap();
    let rows = bodies(&now, "beta").await;
    assert_eq!(rows.len(), 300);
    assert!(rows.iter().all(|row| row.starts_with(THEIRS)));
}

/// One process has the file open, and another file takes its place. Whoever
/// joins before the first has noticed does not open what nobody has checked:
/// everybody closes, and the next one checks it.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_joins_on_another_file_than_the_one_in_use() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.poll = Duration::from_secs(60);
    let first = Store::start(config, vec![notes("alpha", Overflow::Refuse)]);
    ready(&first, "alpha").await;
    let main = main_file(root.path(), "alpha");
    let other = another(root.path(), true).await;
    std::fs::rename(other, &main).unwrap();

    let second = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
    let marker = root.path().join("she3list.recover");
    let namespace = second.namespace("beta");
    until("a check is asked for", || {
        assert!(namespace.ready().is_err(), "it has joined");
        marker.exists()
    })
    .await;
    assert!(first.shutdown(SOON).await);
    until("it is looked at", || {
        assert!(namespace.ready().is_err(), "it was opened");
        namespace.broken().is_some()
    })
    .await;
}

/// The only process that has the shared file opens what it has checked, and
/// replaces what it has checked.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_comes_in_between_is_checked_first() {
    for way in [
        None,
        Some(Fault::ByDeletingAndCopying),
        Some(Fault::ByCopyingOver),
    ] {
        for moment in [
            Fault::ReplaceBeforeOpening,
            Fault::ReplaceBeforeReplacing,
            Fault::ReplaceWhileReplacing,
        ] {
            let case = format!("{moment:?} {way:?}");
            let opens = moment == Fault::ReplaceBeforeOpening;
            let root = tempfile::tempdir().unwrap();
            let first = start(root.path(), both());
            ready(&first, "beta").await;
            assert!(first.shutdown(SOON).await);
            let main = main_file(root.path(), "alpha");
            fold(&main);
            if !opens {
                damage_file(&main).unwrap();
            }
            let other = another(root.path(), opens).await;
            let theirs = std::fs::read(other).unwrap();
            let faults = Faults::default();
            way.into_iter().for_each(|way| faults.once(way));
            faults.once(moment);
            let store = Store::start(config(root.path()).with_faults(&faults), both());
            let namespace = store.namespace("beta");
            if opens {
                let found = broken(&store, "beta").await;
                assert_eq!(found.problem, Problem::Damaged, "{case}");
                assert!(std::fs::read(&main).unwrap() == theirs, "{case}");
            } else {
                let found = broken(&store, "beta").await;
                let _ = namespace.recover(found.found_ms, Request::StartEmpty).await;
                let handle = ready(&store, "beta").await;
                assert_eq!(bodies(&handle, "beta").await.len(), 300, "{case}");
                assert_eq!(store.health().last_recovery, None, "{case}");
            }
        }
    }
}

/// One process has the file open, and the log, or the index of it that all of them
/// share, is deleted. Whoever joins would make another one, and what the two then
/// confirm would overwrite each other. So he stays out, and everybody closes. If only
/// the index is gone, everything is there afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_joins_on_another_log_than_the_one_in_use() {
    for suffix in ["-wal", "-tshm"] {
        let root = tempfile::tempdir().unwrap();
        let mut config = config(root.path());
        config.poll = Duration::from_secs(60);
        let first = Store::start(config, vec![notes("alpha", Overflow::Refuse)]);
        let alpha = ready(&first, "alpha").await;
        add(&alpha, "alpha", "one").await.unwrap();
        let main = main_file(root.path(), "alpha");
        std::fs::remove_file(format!("{}{suffix}", main.display())).unwrap();

        let second = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
        let marker = root.path().join("she3list.recover");
        let namespace = second.namespace("beta");
        until("a check is asked for", || {
            assert!(namespace.ready().is_err(), "it has joined");
            marker.exists()
        })
        .await;
        let refused = add(&alpha, "alpha", "refused").await;
        assert!(refused.is_err(), "{suffix}");
        if suffix == "-wal" {
            let found = broken(&second, "beta").await;
            assert!(found.detail.contains("missing"), "{}", found.detail);
        } else {
            ready(&second, "beta").await;
            let alpha = ready(&first, "alpha").await;
            assert_eq!(bodies(&alpha, "alpha").await, ["one"]);
        }
    }
}
