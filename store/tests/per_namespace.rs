//! A file for each namespace. First the tests about behaviour that both
//! layouts must pass, then what only this one does.
#![allow(clippy::duplicate_mod)] // `common` belongs to each of them.
#[path = "choice.rs"]
mod choice;
#[path = "engine.rs"]
mod engine;
#[path = "namespaces.rs"]
mod namespaces;
#[path = "recovery.rs"]
mod recovery;
#[path = "writer.rs"]
mod writer;

mod common;
use common::*;
use std::{
    os::unix::fs::MetadataExt,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use store::{
    Files, NotDone, Overflow, Problem, ReadError, ReadOnly, Request, State, Store, Waiting, Why,
    sql,
    testing::{Fault, Faults, damage_file, quick_config},
};
use turso::core::{Database, DatabaseOpts, OpenOptions, SqliteDialect, UnixIO};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn beta() -> Vec<store::Registration> {
    vec![notes("beta", Overflow::Refuse)]
}

fn both() -> Vec<store::Registration> {
    [alpha(), beta()].concat()
}

fn wanted(name: &'static str) -> ReadOnly {
    ReadOnly {
        name,
        identity: name,
        versions: 1..=1,
    }
}

/// The bare engine, as another program would open the file.
fn bare(path: &Path, multiprocess: bool) -> Result<Arc<Database>, String> {
    let options = OpenOptions::new(Arc::new(SqliteDialect))
        .db_opts(DatabaseOpts::new().with_multiprocess_wal(multiprocess));
    let io = Arc::new(UnixIO::new().map_err(|error| error.to_string())?);
    Database::open(io, path.to_str().unwrap(), options).map_err(|error| error.to_string())
}

/// Whoever sets nothing gets a file for each namespace.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_for_each_namespace_is_the_default() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::start(store::StoreConfig::new(root.path()), both());
    for name in ["alpha", "beta"] {
        add(&ready(&store, name).await, name, "one").await.unwrap();
        assert!(root.path().join(format!("she3list.{name}.db")).exists());
    }
    assert!(!root.path().join("she3list.db").exists());
    let test = store::testing::TestStore::new(alpha());
    ready(&test.store, "alpha").await;
    let path = test.store.health().files[0].path.clone();
    assert!(path.ends_with("she3list.alpha.db"), "{path:?}");
}

/// Two copies of a service: one has the file, the other is told who, touches
/// nothing, and takes over when the first ends.
#[tokio::test(flavor = "multi_thread")]
async fn one_owner_and_a_clear_answer_for_the_second() {
    let root = tempfile::tempdir().unwrap();
    let owner = start(root.path(), alpha());
    add(&ready(&owner, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let second = start(root.path(), both());
    until("it is refused", || {
        second.namespace("alpha").state() == Some(State::Waiting(Waiting::OwnedElsewhere))
    })
    .await;
    let error = second.namespace("alpha").ready().err().unwrap();
    assert_eq!(error.why, Why::Waiting(Waiting::OwnedElsewhere));
    let number = format!("number {}", std::process::id());
    assert!(
        error.detail.contains(&number) && error.detail.contains("she3list.alpha.db"),
        "{error}"
    );
    // Its other namespace works, and the owner is not disturbed.
    add(&ready(&second, "beta").await, "beta", "beside")
        .await
        .unwrap();
    add(&ready(&owner, "alpha").await, "alpha", "two")
        .await
        .unwrap();
    // It keeps the file while it closes and opens it again.
    for round in 0..5 {
        let before = owner.health().namespaces[0].openings;
        owner.request_check("a look").unwrap();
        // However short it was closed.
        until("it is opened again", || {
            owner.health().namespaces[0].openings > before
        })
        .await;
        add(&ready(&owner, "alpha").await, "alpha", &format!("r{round}"))
            .await
            .unwrap();
        assert!(second.namespace("alpha").ready().is_err());
    }
    assert!(owner.shutdown(SOON).await);
    let handle = ready(&second, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await.len(), 7);
}

/// Another process's namespace cannot be read, and the error says what to do.
/// This process's own can, with the same checks as in the shared file.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_reads() {
    let root = tempfile::tempdir().unwrap();
    let owner = start(root.path(), alpha());
    add(&ready(&owner, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let all = || sql!("SELECT body FROM alpha__notes");
    let rows = owner.reader(wanted("alpha")).query(all()).await.unwrap();
    assert_eq!(rows[0].text(0), Some("one"));
    let mut newer = wanted("alpha");
    newer.versions = 2..=3;
    assert_eq!(
        owner.reader(newer).query(all()).await,
        Err(ReadError::SchemaVersion { found: 1 })
    );
    let mut stranger = wanted("alpha");
    stranger.identity = "someone";
    assert_eq!(
        owner.reader(stranger).query(all()).await,
        Err(ReadError::NoSuchNamespace("alpha".into()))
    );
    // Not registered there, registered but not owned, and without any store.
    let others = [
        start(root.path(), beta()),
        start(root.path(), both()),
        start(root.path(), Vec::new()),
    ];
    until("the second copy is refused", || {
        others[1].namespace("alpha").state() == Some(State::Waiting(Waiting::OwnedElsewhere))
    })
    .await;
    for other in &others {
        let started = Instant::now();
        let error = other.reader(wanted("alpha")).query(all()).await;
        assert_eq!(error, Err(ReadError::OwnedElsewhere("alpha".into())));
        assert!(error.unwrap_err().to_string().contains("over its socket"));
        assert!(started.elapsed() < Duration::from_millis(500));
    }
    let [_, _, nothing] = others;
    assert!(!nothing.health().open && nothing.health().files.is_empty());
    assert!(nothing.snapshot().await.result.is_err());
    assert!(nothing.shutdown(SOON).await);
}

/// Whatever happens to one file, whoever uses another does not notice: in the
/// same process and in another one, while running and at the next start.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_file_concerns_its_namespace_alone() {
    let root = tempfile::tempdir().unwrap();
    let file = |name| main_file(root.path(), name);
    let store = start(root.path(), both());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    let other = ready(&store, "beta").await;
    add(&other, "beta", "kept").await.unwrap();
    store.snapshot().await.result.unwrap();
    add(&other, "beta", "not in the snapshot").await.unwrap();
    let before = std::fs::metadata(file("beta")).unwrap().ino();

    let mut changes = 0;
    std::fs::remove_file(file("alpha")).unwrap();
    let started = Instant::now();
    while store.health().files[0].last_recovery.is_none() {
        assert!(started.elapsed() < SOON);
        add(&other, "beta", &format!("meanwhile {changes}"))
            .await
            .expect("beta is not disturbed");
        assert_eq!(store.namespace("beta").state(), Some(State::Ok));
        assert_eq!(store.namespace("beta").broken(), None);
        changes += 1;
        if let Some(found) = store.namespace("alpha").broken() {
            answer(&store, "alpha", found.found_ms, Request::RestoreSnapshot)
                .await
                .unwrap();
        }
    }
    assert!(changes > 0);
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert!(store.health().files[1].last_recovery.is_none());
    assert_eq!(bodies(&other, "beta").await.len(), changes + 2);
    assert!(store.shutdown(SOON).await);

    // At the next start alpha cannot be opened at all.
    std::fs::remove_file(file("alpha")).unwrap();
    std::os::unix::fs::symlink("/nowhere", file("alpha")).unwrap();
    damage_file(&snapshots(root.path(), "alpha")[0]).unwrap();
    let store = start(root.path(), both());
    let other = ready(&store, "beta").await;
    assert_eq!(bodies(&other, "beta").await.len(), changes + 2);
    let health = store.health();
    assert!(!health.open && health.files[1].open, "{health:?}");
    assert!(store.namespace("alpha").ready().is_err());
    assert!(health.files[1].last_recovery.is_none());
    assert_eq!(std::fs::metadata(file("beta")).unwrap().ino(), before);
    // And then it has neither a file nor a sound snapshot.
    std::fs::remove_file(file("alpha")).unwrap();
    let found = broken(&store, "alpha").await;
    assert_eq!((found.problem, found.snapshot_ms), (Problem::Missing, None));
    let handle = choose(&store, "alpha", Request::StartEmpty).await;
    assert!(bodies(&handle, "alpha").await.is_empty());
    assert_eq!(bodies(&other, "beta").await.len(), changes + 2);
}

/// While one process waits for a choice, the file is still its own: a second
/// copy of the service has nothing to choose, and is told so.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_is_asked() {
    let root = tempfile::tempdir().unwrap();
    let first = start(root.path(), alpha());
    let handle = ready(&first, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    std::fs::remove_file(main_file(root.path(), "alpha")).unwrap();
    let found = broken(&first, "alpha").await;
    let second = start(root.path(), alpha());
    until("it is refused", || {
        second.namespace("alpha").state() == Some(State::Waiting(Waiting::OwnedElsewhere))
    })
    .await;
    assert_eq!(second.namespace("alpha").broken(), None);
    let asked = second.namespace("alpha");
    let refused = asked.recover(found.found_ms, Request::StartEmpty).await;
    let Err(NotDone::Unavailable(why)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(why.why, Why::Waiting(Waiting::OwnedElsewhere));
    assert_eq!(broken(&first, "alpha").await, found);
    let handle = choose(&first, "alpha", Request::StartEmpty).await;
    assert!(bodies(&handle, "alpha").await.is_empty());
}

/// Each file has its own snapshots, at its own interval and up to its own
/// limit, and a failure is reported whichever file it concerns.
#[tokio::test(flavor = "multi_thread")]
async fn each_file_has_its_own_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.snapshot_interval = Some(Duration::from_millis(200));
    config.snapshots_kept = 2;
    let store = Store::start(config, both());
    ready(&store, "alpha").await;
    ready(&store, "beta").await;
    let mut seen = [const { std::collections::BTreeSet::new() }; 2];
    until("several rounds", || {
        for (index, name) in ["alpha", "beta"].into_iter().enumerate() {
            let now = snapshots(root.path(), name);
            assert!(now.len() <= 3, "{now:?}");
            seen[index].extend(now.iter().map(|path| taken(path, name)));
        }
        seen.iter().all(|seen| seen.len() >= 4)
    })
    .await;
    for seen in seen {
        let stamps: Vec<i64> = seen.into_iter().collect();
        assert!(
            stamps.windows(2).all(|pair| pair[1] - pair[0] >= 200),
            "{stamps:?}"
        );
    }
    assert!(store.shutdown(SOON).await);

    let faults = Faults::default();
    let store = Store::start(
        self::common::config(root.path()).with_faults(&faults),
        both(),
    );
    ready(&store, "alpha").await;
    ready(&store, "beta").await;
    faults.once(Fault::Snapshot);
    assert!(store.snapshot().await.result.is_err(), "one of the two");
    let health = store.health();
    let failed = |file: &&store::FileHealth| file.last_snapshot.as_ref().unwrap().result.is_err();
    assert_eq!(health.files.iter().filter(failed).count(), 1);
    assert!(health.last_snapshot.unwrap().result.is_err());
    assert!(store.snapshot().await.result.is_ok());
    assert!(store.health().last_snapshot.unwrap().result.is_ok());
}

/// A flood, and a transaction that is held open, cost the others nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_waits_for_another_namespaces_writer() {
    let mut first = notes("alpha", Overflow::DropOldest);
    first.transaction_limit = Duration::from_secs(20);
    let test = test_store(vec![first, notes("beta", Overflow::Refuse)]);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    let mut held = alpha.transaction().await.unwrap();
    let insert = "INSERT INTO alpha__notes(body) VALUES (?1)";
    held.execute(sql!(insert, "held")).await.unwrap();
    for index in 0..5000 {
        alpha
            .submit(vec![sql!(insert, format!("flood {index}"))])
            .unwrap();
    }
    for index in 0..20 {
        add(&beta, "beta", &format!("note {index}")).await.unwrap();
    }
    // All of that while the transaction was open.
    held.execute(sql!(insert, "still held")).await.unwrap();
    held.commit().await.unwrap();
    assert_eq!(bodies(&beta, "beta").await.len(), 20);
}

/// Versions of the engine only have to agree on one file, and that has one
/// owner.
#[tokio::test(flavor = "multi_thread")]
async fn processes_with_different_engines_work_side_by_side() {
    let root = tempfile::tempdir().unwrap();
    let old = start(root.path(), alpha());
    add(&ready(&old, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    let record = |name| root.path().join(format!("{}.engine", stem(name)));
    std::fs::write(record("alpha"), "version=0.7.0\n").unwrap();
    let new = start(root.path(), both());
    add(&ready(&new, "beta").await, "beta", "two")
        .await
        .unwrap();
    add(&ready(&old, "alpha").await, "alpha", "three")
        .await
        .unwrap();
    assert!(old.shutdown(SOON).await);
    let handle = ready(&new, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, ["one", "three"]);
    let copies = |name| {
        let all = snapshots(root.path(), name);
        let copy = |path: &&std::path::PathBuf| path.to_string_lossy().contains("before-turso");
        all.iter().filter(copy).count()
    };
    assert_eq!((copies("alpha"), copies("beta")), (1, 0));
}

/// A process that is set to the wrong layout would start with an empty
/// database and say nothing. It is kept out instead, and leaves no trace.
#[tokio::test(flavor = "multi_thread")]
async fn the_two_layouts_do_not_mix() {
    let other_of = |files| match files {
        Files::Shared => Files::PerNamespace,
        Files::PerNamespace => Files::Shared,
    };
    for files in [Files::Shared, Files::PerNamespace] {
        for (record_lost, only_snapshots) in [(false, false), (true, false), (true, true)] {
            let root = tempfile::tempdir().unwrap();
            let with = |files| {
                let mut config = quick_config(root.path());
                config.files = files;
                Store::start(config, alpha())
            };
            let first = with(files);
            add(&ready(&first, "alpha").await, "alpha", "one")
                .await
                .unwrap();
            if only_snapshots {
                first.snapshot().await.result.unwrap();
            }
            assert!(first.shutdown(SOON).await);
            let record = root.path().join("she3list.layout");
            assert!(record.exists());
            if record_lost {
                std::fs::remove_file(&record).unwrap();
            }
            let main = match files {
                Files::Shared => root.path().join("she3list.db"),
                Files::PerNamespace => root.path().join("she3list.alpha.db"),
            };
            if only_snapshots {
                std::fs::remove_file(main).unwrap();
            }
            let list = || {
                let entries = std::fs::read_dir(root.path()).unwrap();
                let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
                names.sort();
                names
            };
            let before = list();
            let second = with(other_of(files));
            until("it is refused", || {
                second.health().detail.contains("other layout")
            })
            .await;
            assert!(second.namespace("alpha").ready().is_err());
            assert!(second.shutdown(SOON).await);
            assert_eq!(list(), before);
            let third = with(files);
            let handle = match only_snapshots {
                true => choose(&third, "alpha", Request::RestoreSnapshot).await,
                false => ready(&third, "alpha").await,
            };
            assert_eq!(bodies(&handle, "alpha").await, ["one"]);
        }
    }
    // What this version does not know it does not touch.
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("she3list.layout"), "files=later\n").unwrap();
    let store = start(root.path(), alpha());
    until("it is refused", || {
        store.health().detail.contains("does not know: `later`")
    })
    .await;
}

/// How a shared store can be taken apart: a snapshot of it holds all
/// namespaces, and each owner finds its own tables in a copy.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_of_the_shared_file_serves_one_namespace() {
    let old = tempfile::tempdir().unwrap();
    let mut shared = quick_config(old.path());
    shared.files = Files::Shared;
    let store = Store::start(shared, both());
    add(&ready(&store, "alpha").await, "alpha", "a")
        .await
        .unwrap();
    add(&ready(&store, "beta").await, "beta", "b")
        .await
        .unwrap();
    let copy = store.snapshot().await.result.unwrap();
    assert!(store.shutdown(SOON).await);
    let new = tempfile::tempdir().unwrap();
    for name in ["alpha", "beta"] {
        std::fs::copy(&copy, main_file(new.path(), name)).unwrap();
    }
    let store = start(new.path(), both());
    for (name, body) in [("alpha", "a"), ("beta", "b")] {
        let handle = ready(&store, name).await;
        assert_eq!(bodies(&handle, name).await, [body]);
        add(&handle, name, "more").await.unwrap();
    }
    assert!(store.health().last_recovery.is_none());
}

/// Another process that opens this file with the bare engine, and ends.
fn stranger(path: &Path) -> String {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_stranger", "--nocapture"])
        .env("STORE_STRANGER", path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Not a test: what `stranger` runs.
#[test]
fn a_stranger() {
    if let Some(path) = std::env::var_os("STORE_STRANGER") {
        for multiprocess in [false, true] {
            match bare(Path::new(&path), multiprocess) {
                Ok(_) => println!("OPENED"),
                Err(error) => println!("REFUSED {error}"),
            }
        }
    }
}

/// Behind the store's lock there is a second one, the engine's own. It must
/// outlast commits, reads, snapshots and looks at the files, because it is what
/// is left if somebody deletes the store's.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_keeps_strangers_out_as_well() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    let main = main_file(root.path(), "alpha");
    for body in ["one", "two"] {
        add(&handle, "alpha", body).await.unwrap();
        bodies(&handle, "alpha").await;
        store.snapshot().await.result.unwrap();
        store.health();
        tokio::time::sleep(Duration::from_millis(120)).await;
        let said = stranger(&main);
        assert_eq!(said.matches("REFUSED").count(), 2, "{said}");
        assert!(!said.contains("OPENED"), "{said}");
    }

    // The store's own lock file is deleted. The owner notices and makes a new
    // one, and a second store does not get in.
    let lock = root.path().join("alpha.owner.lock");
    let before = std::fs::metadata(&lock).unwrap().ino();
    let keep = std::fs::File::open(&lock).unwrap(); // so that its number is not used again
    std::fs::remove_file(&lock).unwrap();
    until("a new lock", || {
        std::fs::metadata(&lock).is_ok_and(|new| new.ino() != before)
    })
    .await;
    drop(keep);
    add(&ready(&store, "alpha").await, "alpha", "three")
        .await
        .unwrap();
    let second = start(root.path(), alpha());
    until("it is refused", || {
        second.namespace("alpha").state() == Some(State::Waiting(Waiting::OwnedElsewhere))
    })
    .await;
    // First, or it takes the file over before the stranger comes.
    assert!(second.shutdown(SOON).await);
    assert!(store.shutdown(SOON).await);
    let said = stranger(&main);
    assert!(said.contains("OPENED"), "{said}");
}

/// The log is emptied between reads, and never under one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_log_is_emptied_without_disturbing_readers() {
    let root = tempfile::tempdir().unwrap();
    let mut only = notes("alpha", Overflow::Refuse);
    only.transaction_limit = Duration::from_secs(20);
    let mut config = config(root.path());
    config.read_limit = Duration::from_secs(30);
    let store = Store::start(config, vec![only]);
    let handle = ready(&store, "alpha").await;
    let log =
        || std::fs::metadata(root.path().join("she3list.alpha.db-wal")).map_or(0, |m| m.len());
    let fill = |tag: usize| {
        let insert = "INSERT INTO alpha__notes(body) VALUES (?1)";
        let text = "x".repeat(60_000);
        (0..40)
            .map(|index| sql!(insert, format!("{tag} {index} {text}")))
            .collect::<Vec<_>>()
    };
    handle.write(fill(0)).await.unwrap();
    // Both counts are of one state, with a long pause between them.
    let pause = "SELECT count(*) FROM (WITH RECURSIVE n(i) AS \
                 (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<400000) SELECT i FROM n)";
    let reads: Vec<_> = (0..3)
        .map(|_| {
            let handle = handle.clone();
            tokio::spawn(async move {
                for _ in 0..6 {
                    let sum = "SELECT count(*), sum(length(body)) FROM alpha__notes";
                    let seen = handle
                        .query_all(vec![sql!(sum), sql!(pause), sql!(sum)])
                        .await
                        .expect("read");
                    assert_eq!(seen[0][0].integer(0), seen[2][0].integer(0));
                    assert_eq!(seen[0][0].integer(1), seen[2][0].integer(1));
                    assert_eq!(seen[0][0].integer(0).unwrap() % 40, 0);
                }
            })
        })
        .collect();
    let (mut round, mut longest) = (0, 0);
    while reads.iter().any(|read| !read.is_finished()) {
        round += 1;
        handle.write(fill(round)).await.unwrap();
        longest = longest.max(log());
    }
    for read in reads {
        read.await.unwrap();
    }
    handle.write(fill(round + 1)).await.unwrap();
    until("the log is empty", || log() < 4 << 20).await;
    assert!(longest < 256 << 20, "{longest}");
    let rows = handle
        .query(sql!("SELECT count(*) FROM alpha__notes"))
        .await
        .unwrap();
    assert_eq!(rows[0].integer(0), Some(40 * (round as i64 + 2)));
    assert!(store.health().last_recovery.is_none());
}

/// Two stores in one process, each with a namespace of its own, as a daemon has
/// that wants to keep two kinds of data apart. One goes, breaks and ends without
/// the other. A third one with a namespace that is taken waits for it.
#[tokio::test(flavor = "multi_thread")]
async fn one_process_may_have_a_store_for_each_namespace() {
    let root = tempfile::tempdir().unwrap();
    // What a daemon has: the settings for tests let more pass.
    let start = |name| {
        let mut config = store::StoreConfig::new(root.path());
        (config.retry, config.poll) = (Duration::from_millis(50), Duration::from_millis(50));
        config.snapshot_interval = None;
        Store::start(config, vec![notes(name, Overflow::Refuse)])
    };
    let (first, second) = (start("alpha"), start("beta"));
    let alpha = ready(&first, "alpha").await;
    let beta = ready(&second, "beta").await;
    add(&alpha, "alpha", "one").await.unwrap();
    add(&beta, "beta", "two").await.unwrap();
    assert_eq!(first.health().files.len(), 1);
    let not_here = second.namespace("alpha").ready().err().unwrap();
    assert_eq!(not_here.why, Why::NotRegistered);

    // A snapshot, a question and an end are each store's own.
    first.snapshot().await.result.unwrap();
    assert!(snapshots(root.path(), "beta").is_empty());
    let garbage = root.path().join("garbage");
    std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
    std::fs::rename(&garbage, main_file(root.path(), "alpha")).unwrap();
    broken(&first, "alpha").await;
    assert_eq!(second.namespace("beta").broken(), None);
    add(&beta, "beta", "three").await.unwrap();

    // The same namespace twice: the second one waits until the first has ended.
    let third = start("beta");
    until("it is refused", || {
        let state = third.namespace("beta").state();
        state == Some(State::Waiting(Waiting::OwnedElsewhere))
    })
    .await;
    assert!(first.shutdown(SOON).await);
    add(&beta, "beta", "four").await.unwrap();
    assert!(second.shutdown(SOON).await);
    let handle = ready(&third, "beta").await;
    assert_eq!(bodies(&handle, "beta").await, ["two", "three", "four"]);
}

/// The file of one namespace is replaced, and a write finds that out. Reading goes
/// on until then, and in the other namespace it goes on all the time, through the
/// same opening.
#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_file_disturbs_no_reader_of_another() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.poll = Duration::from_secs(600);
    let store = Store::start(config, both());
    let (first, second) = (ready(&store, "alpha").await, ready(&store, "beta").await);
    add(&first, "alpha", "one").await.unwrap();
    add(&second, "beta", "two").await.unwrap();
    let main = main_file(root.path(), "alpha");
    let other = main.with_extension("other");
    std::fs::write(&other, "not a database".repeat(1000)).unwrap();
    std::fs::rename(other, &main).unwrap();
    assert_eq!(bodies(&first, "alpha").await, ["one"]);
    let reading = async {
        let mut reads = 0;
        while store.namespace("alpha").broken().is_none() {
            assert_eq!(bodies(&second, "beta").await, ["two"]);
            reads += 1;
        }
        reads
    };
    let reading = tokio::time::timeout(SOON, reading);
    let (written, reads) = tokio::join!(add(&first, "alpha", "three"), reading);
    let reads = reads.expect("the write has found out");
    assert!(matches!(written, Err(error) if error.nothing_stored()));
    assert!(reads > 0);
    let now = store.namespace("beta").ready().unwrap();
    assert_eq!(now.opening(), second.opening());
    add(&second, "beta", "four").await.unwrap();
}
