//! A namespace that takes no snapshots. Damage does not wait for a person, or
//! waits for him each time, and nothing is left lying about that somebody may
//! have wiped.
mod common;
use common::*;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Copies, Files, NotDone, Overflow, Problem, Registration, Request, Store, sql,
    testing::{Fault, Faults, damage_file, quick_config},
};

/// Those whose owner has laid down that damage starts empty.
const WITHOUT: [Copies; 2] = [Copies::OnlyDamaged, Copies::Never];
/// All that take no snapshots.
const NO_SNAPSHOTS: [Copies; 3] = [Copies::OnlyDamaged, Copies::Never, Copies::AskEachTime];
const REQUESTS: [Request; 4] = [
    Request::RestoreSnapshot,
    Request::StartEmpty,
    Request::DeleteAndStartEmpty,
    Request::TryAgain,
];
const SECRET: &str = "a password that was copied";
const NOTHING: [PathBuf; 0] = [];

fn alpha(copies: Copies) -> Vec<Registration> {
    vec![notes("alpha", Overflow::Refuse).copies(copies)]
}

fn main_file(root: &Path) -> PathBuf {
    common::main_file(root, "alpha")
}

/// Run the cases of a test, several at a time: each has a directory of its own and mostly
/// waits.
async fn side_by_side<T: Future<Output = ()> + Send + 'static>(cases: impl Iterator<Item = T>) {
    let few = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
    let mut running = tokio::task::JoinSet::new();
    for case in cases {
        let few = std::sync::Arc::clone(&few);
        running.spawn(async move {
            let _turn = few.acquire().await.unwrap();
            case.await;
        });
    }
    while let Some(ended) = running.join_next().await {
        ended.unwrap_or_else(|error| std::panic::resume_unwind(error.into_panic()));
    }
}

/// Every file below the directory that contains the text.
fn holding(root: &Path, text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for directory in [root.to_owned(), root.join("snapshots")] {
        for entry in std::fs::read_dir(directory).into_iter().flatten() {
            let path = entry.unwrap().path();
            let contents = std::fs::read(&path).unwrap_or_default();
            if contents
                .windows(text.len())
                .any(|part| part == text.as_bytes())
            {
                found.push(path);
            }
        }
    }
    found
}

/// A database with the secret in it, closed.
async fn with_secret(root: &Path, copies: Copies) {
    let store = start(root, alpha(copies));
    let handle = ready(&store, "alpha").await;
    let rows = (0..300).map(|index| format!("{SECRET} {index} {}", "x".repeat(300)));
    add_many(&handle, "alpha", rows).await;
    if copies == Copies::Snapshots {
        store.snapshot().await.result.unwrap();
    }
    assert!(store.shutdown(SOON).await);
    fold(&main_file(root));
}

/// Neither on its own nor on request, and whoever asks is told why.
#[tokio::test(flavor = "multi_thread")]
async fn no_snapshot_is_ever_taken() {
    for copies in NO_SNAPSHOTS {
        let root = tempfile::tempdir().unwrap();
        let mut config = config(root.path());
        config.snapshot_interval = Some(Duration::from_millis(50));
        let both = || [alpha(copies), vec![notes("beta", Overflow::Refuse)]].concat();
        let store = Store::start(config, both());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", SECRET).await.unwrap();
        add(&ready(&store, "beta").await, "beta", "one")
            .await
            .unwrap();
        until("the other one has several", || {
            snapshots(root.path(), "beta").len() > 2
        })
        .await;
        // Of the two, only the other one is asked.
        store.snapshot().await.result.unwrap();
        assert!(snapshots(root.path(), "alpha").is_empty());
        let files = store.health().files;
        assert_eq!(
            (files[0].copies, files[1].copies),
            (copies, Copies::Snapshots)
        );
        assert!(files[0].last_snapshot.is_none() && files[1].last_snapshot.is_some());
        assert!(store.shutdown(SOON).await);
        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        let refused = store.snapshot().await.result.unwrap_err();
        assert!(refused.contains("takes snapshots"), "{refused}");
    }
}

/// Missing or damaged, it starts empty at once, and says so. The damaged file is
/// kept or deleted, as was laid down.
#[tokio::test(flavor = "multi_thread")]
async fn damage_starts_empty_at_once() {
    for copies in WITHOUT {
        for wrong in ["missing", "a bad page", "no bytes", "only the log"] {
            let case = format!("{copies:?}, {wrong}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let main = main_file(root.path());
            match wrong {
                "missing" => std::fs::remove_file(&main).unwrap(),
                "a bad page" => damage_file(&main).unwrap(),
                "no bytes" => std::fs::write(&main, "").unwrap(),
                _ => {
                    std::fs::remove_file(&main).unwrap();
                    std::fs::write(format!("{}-wal", main.display()), SECRET).unwrap();
                }
            }
            let store = start(root.path(), alpha(copies));
            let handle = ready(&store, "alpha").await;
            assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
            add(&handle, "alpha", "goes on").await.unwrap();
            assert_eq!(store.namespace("alpha").broken(), None);
            let health = store.health();
            let record = health.last_recovery.expect("a report");
            assert_eq!((record.chosen, record.restored_from_ms), (None, None));
            assert!(!record.reason.is_empty() && record.at_ms > 0);
            let never = copies == Copies::Never;
            assert_eq!(record.deleted, never, "{case}");
            if never {
                assert!(record.moved_aside.is_empty() && health.set_aside.is_empty());
                assert_eq!(holding(root.path(), SECRET), [] as [PathBuf; 0], "{case}");
            } else if wrong == "a bad page" {
                assert!(health.set_aside.contains(&record.moved_aside[0]));
                assert_eq!(
                    holding(root.path(), SECRET),
                    [record.moved_aside[0].clone()]
                );
            }
        }
    }
}

/// The same while the service runs: it loses its data and goes on, without a
/// restart and without a question.
#[tokio::test(flavor = "multi_thread")]
async fn damage_at_run_time_starts_empty_too() {
    for copies in WITHOUT {
        let test = store::testing::TestStore::new(alpha(copies));
        let handle = ready(&test.store, "alpha").await;
        add(&handle, "alpha", "one").await.unwrap();
        let main = test.store.health().files[0].path.clone();
        std::fs::remove_file(&main).unwrap();
        until("it is replaced", || {
            test.store.health().last_recovery.is_some()
        })
        .await;
        let handle = ready(&test.store, "alpha").await;
        assert!(bodies(&handle, "alpha").await.is_empty());
        // A false alarm is not damage.
        add(&handle, "alpha", "two").await.unwrap();
        test.faults.once(Fault::Damage);
        add(&handle, "alpha", "three").await.unwrap_err();
        let handle = ready(&test.store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, ["two"]);
    }
}

/// If nobody can tell whether the file is damaged, it is not given up without a
/// question, whatever was laid down.
#[tokio::test(flavor = "multi_thread")]
async fn an_unclear_file_is_not_given_up() {
    for copies in WITHOUT {
        for request in [Request::TryAgain, Request::StartEmpty] {
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let faults = Faults::default();
            let panics = || (0..3).for_each(|_| faults.once(Fault::CheckPanics));
            panics();
            let mut config = config(root.path()).with_faults(&faults);
            config.retry = Duration::from_secs(60);
            let store = Store::start(config, alpha(copies));
            let found = broken(&store, "alpha").await;
            assert_eq!(found.problem, Problem::Unclear);
            assert_eq!(found.deletes, copies == Copies::Never);
            assert_eq!(found.to_string().contains("deletes"), found.deletes);
            let restore = answer(&store, "alpha", found.found_ms, Request::RestoreSnapshot);
            assert_eq!(restore.await, Err(NotDone::NoSnapshot));
            if request == Request::StartEmpty {
                panics();
            }
            let handle = choose(&store, "alpha", request).await;
            let left = bodies(&handle, "alpha").await.len();
            assert_eq!(left, if request == Request::TryAgain { 300 } else { 0 });
            let record = store.health().last_recovery;
            assert_eq!(
                record.map(|record| (record.chosen, record.deleted)),
                (request == Request::StartEmpty).then_some((Some(request), found.deletes))
            );
        }
    }
}

/// To try again is to look, and not to agree to an empty start, although such a
/// file starts empty without a question if nobody is there to be asked.
#[tokio::test(flavor = "multi_thread")]
async fn trying_again_replaces_nothing() {
    for copies in WITHOUT {
        for wrong in ["the check fails", "a bad page", "missing"] {
            let case = format!("{copies:?}, {wrong}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let main = main_file(root.path());
            let faults = Faults::default();
            (0..3).for_each(|_| faults.once(Fault::CheckPanics));
            let mut config = config(root.path()).with_faults(&faults);
            // Nothing but the request makes the store look again.
            (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
            let store = Store::start(config, alpha(copies));
            let found = broken(&store, "alpha").await;
            assert_eq!(found.problem, Problem::Unclear);
            match wrong {
                "the check fails" => faults.always(Fault::CheckErrs),
                "a bad page" => damage_file(&main).unwrap(),
                _ => std::fs::rename(&main, root.path().join("elsewhere")).unwrap(),
            }
            let before = std::fs::read(&main).ok();
            let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
            let Err(NotDone::StillBroken(found)) = again else {
                panic!("{case}: {again:?}");
            };
            let expected = if wrong == "missing" {
                Problem::Missing
            } else {
                Problem::Damaged
            };
            assert_eq!(found.problem, expected, "{case}");
            assert!(std::fs::read(&main).ok() == before, "{case}");
            assert!(store.health().last_recovery.is_none(), "{case}");

            // What the person does or chooses now is done.
            faults.clear();
            let (request, left) = match wrong {
                "a bad page" => (Request::StartEmpty, 0),
                "missing" => {
                    std::fs::rename(root.path().join("elsewhere"), &main).unwrap();
                    (Request::TryAgain, 300)
                }
                _ => (Request::TryAgain, 300),
            };
            let done = answer(&store, "alpha", found.found_ms, request).await;
            assert_eq!(done, Ok(()), "{case}");
            let handle = ready(&store, "alpha").await;
            assert_eq!(bodies(&handle, "alpha").await.len(), left, "{case}");
        }
    }
}

/// The file can be opened again, but is closed before the namespace is ready,
/// and the next check fails. The request is still the one to try again.
#[tokio::test(flavor = "multi_thread")]
async fn trying_again_replaces_nothing_at_the_second_look_either() {
    for copies in WITHOUT {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let faults = Faults::default();
        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
        let mut config = config(root.path()).with_faults(&faults);
        config.retry = Duration::from_secs(60);
        let store = Store::start(config, alpha(copies));
        let found = broken(&store, "alpha").await;
        faults.always(Fault::PrepareErrs);
        let namespace = store.namespace("alpha");
        let (again, ()) = tokio::join!(
            namespace.recover(found.found_ms, Request::TryAgain),
            async {
                until("it has been opened", || namespace.broken().is_none()).await;
                faults.always(Fault::CheckErrs);
            }
        );
        assert!(matches!(again, Err(NotDone::StillBroken(_))), "{again:?}");
        assert!(store.health().last_recovery.is_none(), "{copies:?}");
        faults.clear();
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300);
    }
}

/// The service took snapshots until yesterday, and has set aside a damaged file.
/// From now on it may not have them, so they go, but only once the database is
/// known to be sound. Those of others stay.
#[tokio::test(flavor = "multi_thread")]
async fn copies_from_before_are_deleted() {
    for copies in NO_SNAPSHOTS {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), Copies::Snapshots).await;
        damage_file(&main_file(root.path())).unwrap();
        let old = || {
            [
                alpha(Copies::Snapshots),
                vec![notes("beta", Overflow::Refuse)],
            ]
            .concat()
        };
        let store = start(root.path(), old());
        ready(&store, "beta").await;
        choose(&store, "alpha", Request::StartEmpty).await;
        store.snapshot().await.result.unwrap();
        assert!(store.shutdown(SOON).await);
        assert_eq!(holding(root.path(), SECRET).len(), 2);
        // An engine that is new here first makes a copy.
        std::fs::write(root.path().join("she3list.alpha.engine"), "version=0.7.0\n").unwrap();

        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        assert!(snapshots(root.path(), "alpha").is_empty());
        assert_eq!(snapshots(root.path(), "beta").len(), 1);
        let kept = usize::from(copies != Copies::Never);
        assert_eq!(holding(root.path(), SECRET).len(), kept, "{copies:?}");
        assert_eq!(store.health().set_aside.is_empty(), kept == 0);
    }
}

/// The process dies while it replaces the database. The next one goes on.
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_start_is_finished() {
    for copies in WITHOUT {
        for fault in [Fault::RecoveryPanicsHalfway, Fault::RecoveryPanicsAtTheEnd] {
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            damage_file(&main_file(root.path())).unwrap();
            let faults = Faults::default();
            faults.once(fault);
            faults.once(fault);
            let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
            let handle = ready(&store, "alpha").await;
            assert!(bodies(&handle, "alpha").await.is_empty());
            let record = store.health().last_recovery.expect("a report");
            assert_eq!(record.deleted, copies == Copies::Never);
            assert_eq!(record.moved_aside.is_empty(), copies == Copies::Never);
            assert!(!record.reason.contains("missing"), "{record:?}");
        }
    }
}

/// A second copy of the service neither replaces the file nor deletes anything.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_starts_empty() {
    let root = tempfile::tempdir().unwrap();
    let first = start(root.path(), alpha(Copies::Never));
    let handle = ready(&first, "alpha").await;
    let second = start(root.path(), alpha(Copies::Never));
    until("it is refused", || {
        second.namespace("alpha").state()
            == Some(store::State::Waiting(store::Waiting::OwnedElsewhere))
    })
    .await;
    add(&handle, "alpha", "one").await.unwrap();
    std::fs::remove_file(main_file(root.path())).unwrap();
    until("the owner replaces it", || {
        first.health().last_recovery.is_some()
    })
    .await;
    add(&ready(&first, "alpha").await, "alpha", "two")
        .await
        .unwrap();
    let request = answer(&second, "alpha", 1, Request::StartEmpty).await;
    assert!(matches!(request, Err(NotDone::Unavailable(_))));
    assert!(first.shutdown(SOON).await);
    assert_eq!(
        bodies(&ready(&second, "alpha").await, "alpha").await,
        ["two"]
    );
}

/// A snapshot of the shared file holds everybody's data, so there it cannot be
/// promised. The namespace is refused instead, and the others are not.
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_file_cannot_promise_it() {
    for copies in NO_SNAPSHOTS {
        let root = tempfile::tempdir().unwrap();
        let mut config = quick_config(root.path());
        config.files = Files::Shared;
        let store = Store::start(
            config,
            [alpha(copies), vec![notes("beta", Overflow::Refuse)]].concat(),
        );
        add(&ready(&store, "beta").await, "beta", "one")
            .await
            .unwrap();
        let error = store.namespace("alpha").ready().err().unwrap();
        let refused = store::Why::Disabled(store::Refusal::RegistrationInvalid);
        assert_eq!(error.why, refused);
        assert!(error.detail.contains("a file of its own"), "{error}");
        store.snapshot().await.result.unwrap();
    }
}

/// The files that a service keeps in the directory for large contents.
fn large(ready: &store::Ready) -> Vec<String> {
    let entries = std::fs::read_dir(ready.contents().unwrap()).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The place for large contents belongs to the database: it is there when the
/// database is, private, and an empty start takes it away, to where the database
/// went or for good. A restore leaves it, because the old rows name its files.
#[tokio::test(flavor = "multi_thread")]
async fn large_contents_go_where_the_database_goes() {
    use std::os::unix::fs::MetadataExt;
    for (copies, request) in [
        (Copies::Snapshots, Some(Request::RestoreSnapshot)),
        (Copies::Snapshots, Some(Request::StartEmpty)),
        (Copies::OnlyDamaged, None),
        (Copies::Never, None),
        (Copies::AskEachTime, Some(Request::StartEmpty)),
        (Copies::AskEachTime, Some(Request::DeleteAndStartEmpty)),
    ] {
        for (wrong, fault) in ["missing", "a bad page"].into_iter().flat_map(|wrong| {
            [
                None,
                Some(Fault::RecoveryPanicsBetweenFiles),
                Some(Fault::RecoveryPanicsHalfway),
            ]
            .map(|fault| (wrong, fault))
        }) {
            let case = format!("{copies:?} {request:?} {wrong} {fault:?}");
            let root = tempfile::tempdir().unwrap();
            let own = || {
                vec![
                    notes("alpha", Overflow::Refuse)
                        .copies(copies)
                        .with_contents(),
                ]
            };
            let faults = Faults::default();
            let store = Store::start(config(root.path()).with_faults(&faults), own());
            let handle = ready(&store, "alpha").await;
            let place = handle.contents().unwrap();
            assert_eq!(std::fs::metadata(&place).unwrap().mode() & 0o777, 0o700);
            std::fs::write(place.join("digest"), SECRET).unwrap();
            add(&handle, "alpha", "digest").await.unwrap();
            if copies == Copies::Snapshots {
                store.snapshot().await.result.unwrap();
            }
            // It stays through a closing and a check.
            let openings = || store.health().namespaces[0].openings;
            let before = openings();
            store.request_check("a look").unwrap();
            until("it is opened again", || openings() > before).await;
            assert_eq!(large(&ready(&store, "alpha").await), ["digest"]);

            fault.into_iter().for_each(|fault| faults.once(fault));
            let main = main_file(root.path());
            if wrong == "missing" {
                // The log is left, and the process may die after that.
                std::fs::remove_file(&main).unwrap();
            } else {
                let garbage = root.path().join("garbage");
                std::fs::write(&garbage, "no database".repeat(1000)).unwrap();
                std::fs::rename(&garbage, &main).unwrap();
            }
            if let Some(request) = request {
                let found = broken(&store, "alpha").await;
                let done = answer(&store, "alpha", found.found_ms, request).await;
                assert_eq!(done.is_err(), fault.is_some(), "{case}");
            }
            until("it is replaced", || store.health().last_recovery.is_some()).await;
            let handle = ready(&store, "alpha").await;
            assert_eq!(handle.contents().unwrap(), place);
            let restored = request == Some(Request::RestoreSnapshot);
            let expected: &[&str] = if restored { &["digest"] } else { &[] };
            assert_eq!(large(&handle), expected, "{case}");
            assert_eq!(bodies(&handle, "alpha").await, expected, "{case}");
            let set_aside = store.health().set_aside;
            let moved = |path: &&PathBuf| path.join("digest").exists();
            let deleted = copies == Copies::Never || request == Some(Request::DeleteAndStartEmpty);
            let kept = usize::from(!restored && !deleted);
            assert_eq!(set_aside.iter().filter(moved).count(), kept, "{case}");
            if kept == 1 {
                let record = store.health().last_recovery.unwrap();
                // One set with one name, and the report has all of it.
                let first = record.moved_aside[0].display().to_string();
                let name = first.trim_end_matches("-wal");
                let mut reported = record.moved_aside.clone();
                reported.sort();
                assert_eq!(reported, set_aside, "{case}");
                for path in &reported {
                    assert!(path.display().to_string().starts_with(name), "{case}");
                }
                assert!(record.moved_aside.iter().any(|path| moved(&path)), "{case}");
                // Whoever may keep nothing from now on loses that as well.
                assert!(store.shutdown(SOON).await);
                let store = start(root.path(), alpha(Copies::Never));
                ready(&store, "alpha").await;
                assert!(store.health().set_aside.is_empty(), "{case}");
            }
        }
    }
}

/// Nobody has it who did not ask for it, and the shared file cannot offer it.
#[tokio::test(flavor = "multi_thread")]
async fn large_contents_are_asked_for() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha(Copies::Snapshots));
    assert_eq!(ready(&store, "alpha").await.contents(), None);
    let names = std::fs::read_dir(root.path()).unwrap();
    let mut names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    assert!(names.all(|name| !name.contains("contents")));
    let other = tempfile::tempdir().unwrap();
    let mut config = quick_config(other.path());
    config.files = Files::Shared;
    let store = Store::start(
        config,
        vec![notes("alpha", Overflow::Refuse).with_contents()],
    );
    let error = store.namespace("alpha").ready().err().unwrap();
    assert!(error.detail.contains("large contents"), "{error}");
}

/// A new engine first makes a copy. If it cannot read that, a person is asked,
/// and the copy does not lie about until somebody answers.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_cannot_be_read_is_not_left() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let snapshots = root.path().join("snapshots");
        let _ = std::fs::remove_dir_all(&snapshots);
        let main = main_file(root.path());
        damage_file(&main).unwrap();
        std::fs::write(root.path().join("she3list.alpha.engine"), "version=0.7.0\n").unwrap();
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::OtherEngine);
        assert_eq!(holding(root.path(), SECRET), [main], "{copies:?}");
        assert!(store.shutdown(SOON).await);
        let left = std::fs::read_dir(&snapshots).unwrap();
        let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["she3list.alpha.lock"], "{copies:?}");
    }
}

/// The same with a snapshot that fails its check.
#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_that_fails_is_not_left() {
    let test = store::testing::TestStore::new(alpha(Copies::Snapshots));
    let handle = ready(&test.store, "alpha").await;
    add(&handle, "alpha", SECRET).await.unwrap();
    test.faults.once(Fault::DamageSnapshot);
    assert!(test.store.snapshot().await.result.is_err());
    let main = test.store.health().files[0].path.clone();
    let directory = main.parent().unwrap().join("snapshots");
    let left = std::fs::read_dir(directory).unwrap();
    let left = left.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let left: Vec<_> = left.filter(|name| name.contains("partial")).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A disk on which even a new database is damaged. It is replaced once, and then
/// a person is asked, instead of one empty file after the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_database_that_is_damaged_too_is_not_replaced() {
    for copies in WITHOUT {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let faults = Faults::default();
        faults.always(Fault::CheckErrs);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
        // Without their logs.
        let set_aside = || {
            let all = store.health().set_aside;
            let log = |path: &&PathBuf| path.to_string_lossy().ends_with("-wal");
            all.len() - all.iter().filter(log).count()
        };
        until("a person is asked, or it goes on", || {
            store.namespace("alpha").broken().is_some() || set_aside() > 3
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Damaged);
        assert_eq!(set_aside(), usize::from(copies == Copies::OnlyDamaged));
        faults.clear();
        choose(&store, "alpha", Request::TryAgain).await;
    }
}

/// Damage that is met while nobody has been asked starts empty here. But once a
/// person has been asked, nothing is replaced until he has chosen: not when the
/// file changes, not when the store looks again by itself, not when the note
/// about the question is lost while it is open, and not at the next start, which
/// knows of it only from that note.
#[tokio::test(flavor = "multi_thread")]
async fn once_asked_nothing_is_replaced_before_the_answer() {
    for copies in WITHOUT {
        for next in [
            "the file changes",
            "the time to try again",
            "the note is lost",
            "a new start",
        ] {
            let case = format!("{copies:?}, {next}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let main = main_file(root.path());
            let note = root.path().join("she3list.alpha.asked");
            let faults = Faults::default();
            let mut config = config(root.path()).with_faults(&faults);
            let long = Duration::from_secs(60);
            match next {
                "the file changes" | "the note is lost" => config.retry = long,
                // No look can tell anything as long as the check fails, however
                // many there are. So the file is damaged for all that count.
                "the time to try again" => config.poll = long,
                _ => (config.retry, config.poll) = (long, long),
            }
            if next == "the time to try again" {
                faults.always(Fault::CheckPanics);
            } else {
                (0..3).for_each(|_| faults.once(Fault::CheckPanics));
            }
            let mut store = Store::start(config, alpha(copies));
            assert_eq!(broken(&store, "alpha").await.problem, Problem::Unclear);
            assert!(note.exists(), "{case}");
            if next == "the note is lost" {
                std::fs::remove_file(&note).unwrap();
            }
            damage_file(&main).unwrap();
            faults.clear();
            let before = std::fs::read(&main).unwrap();
            if next == "a new start" {
                assert!(store.shutdown(SOON).await);
                store = start(root.path(), alpha(copies));
            }
            let namespace = store.namespace("alpha");
            until("it is looked at again", || {
                let damaged = |found: store::Broken| found.problem == Problem::Damaged;
                namespace.broken().is_some_and(damaged) || namespace.ready().is_ok()
            })
            .await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(store.health().last_recovery.is_none(), "{case}");
            assert!(std::fs::read(&main).unwrap() == before, "{case}");

            // With the answer, the question is over, also for the next time.
            let handle = choose(&store, "alpha", Request::StartEmpty).await;
            assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
            assert!(store.shutdown(SOON).await);
            std::fs::remove_file(&main).unwrap();
            let store = start(root.path(), alpha(copies));
            ready(&store, "alpha").await;
            let record = store.health().last_recovery.unwrap();
            assert_eq!(record.chosen, None, "{case}");
        }
    }
}

/// Nobody is asked because an empty start fails for a while. It goes on by
/// itself, and the service hears why it has to wait.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_start_that_fails_goes_on_without_a_question() {
    for copies in WITHOUT {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        damage_file(&main_file(root.path())).unwrap();
        // The new database cannot be made.
        let obstacle = root.path().join("she3list.alpha.db.new");
        std::fs::create_dir(&obstacle).unwrap();
        let store = start(root.path(), alpha(copies));
        let namespace = store.namespace("alpha");
        until("it says why", || {
            let why = namespace.ready().err().unwrap();
            assert_eq!(namespace.broken(), None, "{copies:?}: {why}");
            why.detail.contains("could not be finished")
        })
        .await;
        std::fs::remove_dir(&obstacle).unwrap();
        let handle = ready(&store, "alpha").await;
        assert!(bodies(&handle, "alpha").await.is_empty());
        let record = store.health().last_recovery.unwrap();
        assert_eq!(
            (record.chosen, record.deleted),
            (None, copies == Copies::Never)
        );
        assert!(!record.reason.contains("missing"), "{record:?}");
    }
}

/// An empty start was written down, and then the process died before it had
/// touched the file. Whoever is asked about that file, and wants to look again,
/// has not agreed to an empty start.
#[tokio::test(flavor = "multi_thread")]
async fn trying_again_does_not_finish_what_has_touched_nothing() {
    for (copies, wrong) in WITHOUT
        .into_iter()
        .flat_map(|copies| ["a bad page", "no bytes"].map(|wrong| (copies, wrong)))
    {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        let begun = root.path().join("she3list.alpha.recovering");
        std::fs::write(&begun, "at_ms=5\nreason=a bad page\n").unwrap();
        let faults = Faults::default();
        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
        let mut config = config(root.path()).with_faults(&faults);
        (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
        let store = Store::start(config, alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Unclear);
        spoil(&main, wrong);
        let before = std::fs::read(&main).unwrap();
        let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
        let Err(NotDone::StillBroken(found)) = again else {
            panic!("{copies:?}: {again:?}");
        };
        assert_eq!(found.problem, Problem::Damaged);
        assert!(std::fs::read(&main).unwrap() == before, "{copies:?}");
        assert!(store.shutdown(SOON).await);
        let store = start(root.path(), alpha(copies));
        assert_eq!(broken(&store, "alpha").await.problem, Problem::Damaged);
        assert!(std::fs::read(&main).unwrap() == before, "{copies:?}");
        choose(&store, "alpha", Request::StartEmpty).await;
        assert_eq!(store.health().last_recovery.unwrap().reason, "a bad page");
    }
}

/// What can go wrong with a closed database.
const WRONG: [&str; 4] = ["missing", "a bad page", "no bytes", "only the log"];

fn spoil(main: &Path, wrong: &str) {
    match wrong {
        "missing" => std::fs::remove_file(main).unwrap(),
        "a bad page" => damage_file(main).unwrap(),
        "no bytes" => std::fs::write(main, "").unwrap(),
        _ => {
            std::fs::remove_file(main).unwrap();
            std::fs::write(format!("{}-wal", main.display()), SECRET).unwrap();
        }
    }
}

/// Everything in the directory that belongs to the database itself.
fn files_of(main: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let name = main.file_name().unwrap().to_str().unwrap();
    let mut found: Vec<_> = std::fs::read_dir(main.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(name)
        })
        .map(|path| (path.clone(), std::fs::read(&path).unwrap_or_default()))
        .collect();
    found.sort();
    found
}

/// The owner's "Ask me each time". Whatever is wrong and whatever was begun
/// without a person, nothing is replaced at any look or start before he has
/// chosen, and then what he has chosen is done.
#[tokio::test(flavor = "multi_thread")]
async fn asked_each_time() {
    let copies = Copies::AskEachTime;
    for (wrong, request) in WRONG.into_iter().flat_map(|wrong| {
        [Request::StartEmpty, Request::DeleteAndStartEmpty].map(|request| (wrong, request))
    }) {
        let case = format!("{wrong}, {request:?}");
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        spoil(&main, wrong);
        let before = files_of(&main);
        for number in 0..4 {
            if number == 2 {
                // By a version whose owner had laid down an empty start.
                let begun = root.path().join("she3list.alpha.recovering");
                std::fs::write(begun, "at_ms=5\nreason=damage\ndeleted=1\n").unwrap();
            }
            let store = start(root.path(), alpha(copies));
            let namespace = store.namespace("alpha");
            let found = broken(&store, "alpha").await;
            assert_eq!((found.copies, found.deletes), (copies, false));
            assert_eq!(
                found.choices(),
                [
                    Request::StartEmpty,
                    Request::DeleteAndStartEmpty,
                    Request::TryAgain
                ]
            );
            let words = found.to_string();
            assert!(
                words.contains("keep the old file") && words.contains("delete the old file"),
                "{words}"
            );
            // To look again changes nothing, and neither does the time.
            let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
            assert!(matches!(again, Err(NotDone::StillBroken(_))), "{again:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(namespace.ready().is_err() && namespace.broken().is_some());
            assert!(store.health().last_recovery.is_none(), "{case}");
            assert!(files_of(&main) == before, "{case}, start {number}");
            assert!(store.shutdown(SOON).await);
        }

        let store = start(root.path(), alpha(copies));
        let handle = choose(&store, "alpha", request).await;
        assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
        let health = store.health();
        let record = health.last_recovery.unwrap();
        assert_eq!(record.chosen, Some(request), "{case}");
        let all = holding(root.path(), SECRET);
        if request == Request::DeleteAndStartEmpty {
            assert!(record.deleted && record.moved_aside.is_empty(), "{case}");
            assert!(health.set_aside.is_empty() && all.is_empty(), "{all:?}");
        } else {
            assert!(!record.deleted, "{case}");
            assert_eq!(record.moved_aside, health.set_aside, "{case}");
            let kept = usize::from(["a bad page", "only the log"].contains(&wrong));
            assert_eq!(all.len(), kept, "{case}: {all:?}");
            assert!(all.iter().all(|path| record.moved_aside.contains(path)));
        }
        // Each time: the answer was for that one.
        add(&handle, "alpha", "two").await.unwrap();
        assert!(store.shutdown(SOON).await);
        fold(&main);
        spoil(&main, wrong);
        let store = start(root.path(), alpha(copies));
        broken(&store, "alpha").await;
    }
}

/// The same while the service runs.
#[tokio::test(flavor = "multi_thread")]
async fn asked_each_time_while_it_runs() {
    let test = store::testing::TestStore::new(alpha(Copies::AskEachTime));
    let handle = ready(&test.store, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    let broken = test.break_database("alpha").await;
    assert_eq!(broken.problem, Problem::Damaged);
    assert!(add(&handle, "alpha", "two").await.is_err());
    let handle = choose(&test.store, "alpha", Request::DeleteAndStartEmpty).await;
    assert!(bodies(&handle, "alpha").await.is_empty());
    assert!(test.store.health().set_aside.is_empty());
}

/// What a question offers is exactly what is accepted, whatever is kept.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_offered_is_what_is_accepted() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        for request in REQUESTS {
            let case = format!("{copies:?} {request:?}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let faults = Faults::default();
            (0..3).for_each(|_| faults.once(Fault::CheckPanics));
            let mut config = config(root.path()).with_faults(&faults);
            config.retry = Duration::from_secs(60);
            let store = Store::start(config, alpha(copies));
            let found = broken(&store, "alpha").await;
            assert_eq!(found.choices().contains(&request), found.offers(request));
            let done = answer(&store, "alpha", found.found_ms, request).await;
            if found.offers(request) {
                assert_eq!(done, Ok(()), "{case}");
                continue;
            }
            let expected = match request {
                Request::RestoreSnapshot => NotDone::NoSnapshot,
                _ => NotDone::NotOffered,
            };
            assert_eq!(done, Err(expected), "{case}");
            assert_eq!(store.namespace("alpha").broken(), Some(found), "{case}");
            // With the snapshot, if there is one.
            let there = 1 + usize::from(copies == Copies::Snapshots);
            assert_eq!(holding(root.path(), SECRET).len(), there, "{case}");
        }
    }
}

/// The process dies while it does what was chosen. The next one finishes that,
/// and nothing else, without a question.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_chosen_is_finished_as_it_was_chosen() {
    let copies = Copies::AskEachTime;
    for (request, fault) in [Request::StartEmpty, Request::DeleteAndStartEmpty]
        .into_iter()
        .flat_map(|request| {
            [
                Fault::RecoveryPanicsBetweenFiles,
                Fault::RecoveryPanicsHalfway,
                Fault::RecoveryPanicsAtTheEnd,
            ]
            .map(|fault| (request, fault))
        })
    {
        let case = format!("{request:?} {fault:?}");
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        damage_file(&main_file(root.path())).unwrap();
        let faults = Faults::default();
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
        let found = broken(&store, "alpha").await;
        faults.always(fault);
        let died = answer(&store, "alpha", found.found_ms, request).await;
        assert!(died.is_err(), "{case}");
        assert!(store.shutdown(SOON).await);

        let store = start(root.path(), alpha(copies));
        let handle = ready(&store, "alpha").await;
        assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
        let record = store.health().last_recovery.unwrap();
        assert_eq!(record.chosen, Some(request), "{case}");
        let delete = request == Request::DeleteAndStartEmpty;
        assert_eq!(record.deleted, delete, "{case}");
        assert_eq!(record.moved_aside.is_empty(), delete, "{case}");
        let left = holding(root.path(), SECRET).len();
        assert_eq!(left, usize::from(!delete), "{case}");
    }
}

/// The damaged file was to be kept, and is under its new name already when that
/// fails. Then the person prefers to delete it. That goes for all of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_mind_deletes_what_was_moved_already() {
    for reported in [true, false] {
        let copies = Copies::AskEachTime;
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        damage_file(&main).unwrap();
        // The new database cannot be made.
        let obstacle = root.path().join("she3list.alpha.db.new");
        std::fs::create_dir(&obstacle).unwrap();
        let mut config = config(root.path());
        (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
        let store = Store::start(config, alpha(copies));
        let found = broken(&store, "alpha").await;
        let failed = answer(&store, "alpha", found.found_ms, Request::StartEmpty).await;
        let Err(NotDone::StillBroken(found)) = failed else {
            panic!("{failed:?}");
        };
        let moved = holding(root.path(), SECRET);
        assert!(moved.len() == 1 && moved[0] != main, "{moved:?}");
        if !reported {
            // As if it had died before it could say what it had moved.
            let begun = root.path().join("she3list.alpha.recovering");
            std::fs::write(begun, "at_ms=5\nreason=damage\nchosen=empty\n").unwrap();
            let name = moved[0].display().to_string();
            let stamp = name.rsplit_once('-').unwrap().1;
            let moving = root.path().join("she3list.alpha.db.moving");
            std::fs::write(moving, format!("stamp={stamp}\n")).unwrap();
        }
        std::fs::remove_dir(&obstacle).unwrap();
        let request = Request::DeleteAndStartEmpty;
        let done = answer(&store, "alpha", found.found_ms, request).await;
        assert_eq!(done, Ok(()));
        assert_eq!(holding(root.path(), SECRET), [] as [PathBuf; 0]);
        let health = store.health();
        assert!(health.set_aside.is_empty(), "{:?}", health.set_aside);
        let record = health.last_recovery.unwrap();
        assert!(record.deleted && record.moved_aside.is_empty());
    }
}

/// A report that names files which the store did not set aside: elsewhere, with
/// another name, on a way through a link, or a link itself. None of them is
/// touched, whatever the report says, and the person hears of it.
#[tokio::test(flavor = "multi_thread")]
async fn only_what_the_store_set_aside_is_deleted() {
    for (copies, request) in [
        (Copies::Never, None),
        (Copies::AskEachTime, Some(Request::DeleteAndStartEmpty)),
    ] {
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join("she3list.alpha.db.unreadable-5");
        let precious = outside.join("precious");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(&precious, "mine").unwrap();
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        damage_file(&main).unwrap();
        let inside = |name: &str| {
            let path = root.path().join(name);
            std::fs::write(&path, "not the store's").unwrap();
            path
        };
        let others = [
            inside("letter"),
            inside("she3list.beta.db.unreadable-5"),
            inside("she3list.alpha.db.unreadable-5.txt"),
        ];
        let link = root.path().join("way");
        std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
        let linked = root.path().join("she3list.alpha.db.unreadable-6-contents");
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        let own = root.path().join("she3list.alpha.db.unreadable-7");
        std::fs::write(&own, SECRET).unwrap();
        let back = root
            .path()
            .join("..")
            .join(elsewhere.path().file_name().unwrap())
            .join("she3list.alpha.db.unreadable-5");
        let mut named = vec![
            outside.clone(),
            link.join(outside.file_name().unwrap()),
            back,
        ];
        named.extend_from_slice(&others);
        named.extend([linked, own.clone()]);
        let mut report = String::from("at_ms=5\nreason=damage\n");
        for path in &named {
            report.push_str(&format!("moved_aside={}\n", path.display()));
        }
        std::fs::write(root.path().join("she3list.alpha.recovering"), report).unwrap();

        let store = start(root.path(), alpha(copies));
        if let Some(request) = request {
            choose(&store, "alpha", request).await;
        }
        ready(&store, "alpha").await;
        assert_eq!(std::fs::read(&precious).unwrap(), b"mine", "{copies:?}");
        for path in &others {
            assert!(path.exists(), "{copies:?}: {}", path.display());
        }
        assert!(!own.exists(), "{copies:?}");
        let record = store.health().last_recovery.unwrap();
        assert!(record.reason.contains("letter"), "{record:?}");
        assert!(record.deleted && record.moved_aside.is_empty());
    }
}

/// The directory of the snapshots is a link to somewhere else. What is there is
/// not the store's, even if it has the names.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_deleted_through_a_link() {
    for copies in NO_SNAPSHOTS {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let elsewhere = tempfile::tempdir().unwrap();
        let names = [
            "she3list.alpha-0000000000005.db",
            "she3list.alpha-0000000000005.db.unreadable-7",
        ]
        .map(|name| elsewhere.path().join(name));
        for name in &names {
            std::fs::write(name, "mine").unwrap();
        }
        let snapshots = root.path().join("snapshots");
        let _ = std::fs::remove_dir_all(&snapshots);
        std::os::unix::fs::symlink(elsewhere.path(), &snapshots).unwrap();
        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        for name in &names {
            assert!(name.exists(), "{copies:?}: {}", name.display());
        }
    }
}

/// All the ways to replace a database that a person can choose under one rule.
fn replacements(copies: Copies) -> Vec<Request> {
    let mut all = vec![Request::StartEmpty];
    match copies {
        Copies::Snapshots => all.push(Request::RestoreSnapshot),
        Copies::AskEachTime => all.push(Request::DeleteAndStartEmpty),
        Copies::OnlyDamaged | Copies::Never => {}
    }
    all
}

/// A person is asked about the database, chooses this, and the process dies
/// while it does it.
async fn chosen_and_killed(root: &Path, copies: Copies, request: Request, fault: Fault) {
    let faults = Faults::default();
    // Whatever was laid down, only a person may give up such a file.
    faults.always(Fault::CheckPanics);
    let mut config = config(root).with_faults(&faults);
    (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
    let store = Store::start(config, alpha(copies));
    let found = broken(&store, "alpha").await;
    let promised = match request {
        Request::StartEmpty => copies == Copies::Never,
        _ => false,
    };
    assert_eq!(found.deletes, promised);
    faults.always(fault);
    let died = answer(&store, "alpha", found.found_ms, request).await;
    assert!(died.is_err(), "{copies:?} {request:?} {fault:?}");
    assert!(store.shutdown(SOON).await);
}

/// The process dies after a person has chosen, and somebody puts another
/// database in the place of the one that he was asked about. The choice was not
/// about that one, so he is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_is_not_carried_out_on_another_file() {
    let all = [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS);
    for (copies, request) in
        all.flat_map(|copies| replacements(copies).into_iter().map(move |r| (copies, r)))
    {
        for fault in [
            Fault::RecoveryPanicsAtTheStart,
            Fault::RecoveryPanicsHalfway,
            Fault::RecoveryPanicsAtTheEnd,
        ] {
            let case = format!("{copies:?} {request:?} {fault:?}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let main = main_file(root.path());
            if copies == Copies::Snapshots {
                let store = start(root.path(), alpha(copies));
                ready(&store, "alpha").await;
                store.snapshot().await.result.unwrap();
                assert!(store.shutdown(SOON).await);
            }
            chosen_and_killed(root.path(), copies, request, fault).await;
            let aside = || {
                let mut all = files_of(&main);
                all.retain(|(path, _)| path.to_string_lossy().contains(".unreadable-"));
                all
            };
            let earlier = aside();

            // From a backup, say, and no better.
            let other = tempfile::tempdir().unwrap();
            with_secret(other.path(), copies).await;
            damage_file(&main_file(other.path())).unwrap();
            let theirs = std::fs::read(main_file(other.path())).unwrap();
            std::fs::write(root.path().join("backup"), &theirs).unwrap();
            for suffix in ["-wal", "-shm", "-tshm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", main.display()));
            }
            std::fs::rename(root.path().join("backup"), &main).unwrap();
            for number in 0..2 {
                let store = start(root.path(), alpha(copies));
                let namespace = store.namespace("alpha");
                until("it is looked at", || {
                    namespace.broken().is_some() || namespace.ready().is_ok()
                })
                .await;
                assert!(namespace.broken().is_some(), "{case}, start {number}");
                assert!(std::fs::read(&main).unwrap() == theirs, "{case}");
                assert!(store.shutdown(SOON).await);
            }

            // What he chooses for this one is done to this one.
            let store = start(root.path(), alpha(copies));
            let request = *replacements(copies).last().unwrap();
            choose(&store, "alpha", request).await;
            if copies != Copies::Never {
                for (path, contents) in earlier {
                    assert!(std::fs::read(&path).unwrap() == contents, "{case}");
                }
            }
            let record = store.health().last_recovery.unwrap();
            assert_eq!(record.chosen, Some(request), "{case}");
        }
    }
}

/// The next start after that. The engine fails on the old database as before, if that is still
/// there, and does not fail on a new one.
fn start_after(root: &Path, copies: Copies, fault: Fault) -> Store {
    let faults = Faults::default();
    if fault == Fault::RecoveryPanicsAtTheStart {
        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
    }
    Store::start(config(root).with_faults(&faults), alpha(copies))
}

/// The same file is still there, and the same is wrong with it, so what was chosen for it is
/// finished.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_that_has_touched_nothing_is_finished() {
    for copies in NO_SNAPSHOTS {
        for request in replacements(copies) {
            let case = format!("{copies:?} {request:?}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            damage_file(&main_file(root.path())).unwrap();
            let fault = Fault::RecoveryPanicsAtTheStart;
            chosen_and_killed(root.path(), copies, request, fault).await;
            let store = start_after(root.path(), copies, fault);
            let handle = ready(&store, "alpha").await;
            assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
            let record = store.health().last_recovery.unwrap();
            assert_eq!(record.chosen, Some(request), "{case}");
        }
    }
}

/// The question is open, and the next version of the service lays down another
/// rule. Whoever was asked has still not answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_outlives_the_rule_it_was_asked_under() {
    let all = || [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS);
    for (first, second) in all().flat_map(|first| all().map(move |second| (first, second))) {
        let case = format!("{first:?}, then {second:?}");
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), first).await;
        let main = main_file(root.path());
        damage_file(&main).unwrap();
        let faults = Faults::default();
        // Under every rule a person is asked about this.
        faults.always(Fault::CheckPanics);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(first));
        broken(&store, "alpha").await;
        assert!(store.shutdown(SOON).await);
        let before = std::fs::read(&main).unwrap();
        let store = start(root.path(), alpha(second));
        let namespace = store.namespace("alpha");
        until("it is looked at", || {
            namespace.broken().is_some() || namespace.ready().is_ok()
        })
        .await;
        assert!(namespace.broken().is_some(), "{case}");
        assert!(std::fs::read(&main).unwrap() == before, "{case}");
        assert!(store.health().last_recovery.is_none(), "{case}");
    }
}

/// The person was told that the old database is kept, or that it is deleted. The
/// process dies, and the next version has another rule. It does what he was told.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_was_told_is_what_is_done() {
    let empty = Request::StartEmpty;
    for (first, request, second, deletes) in [
        (Copies::AskEachTime, empty, Copies::Never, false),
        (Copies::OnlyDamaged, empty, Copies::Never, false),
        (Copies::Snapshots, empty, Copies::Never, false),
        (Copies::Never, empty, Copies::AskEachTime, true),
        (Copies::Never, empty, Copies::OnlyDamaged, true),
        (
            Copies::AskEachTime,
            Request::DeleteAndStartEmpty,
            Copies::Snapshots,
            true,
        ),
    ] {
        for fault in [
            Fault::RecoveryPanicsAtTheStart,
            Fault::RecoveryPanicsBetweenFiles,
            Fault::RecoveryPanicsHalfway,
            Fault::RecoveryPanicsAtTheEnd,
        ] {
            let case = format!("{first:?} {request:?}, then {second:?}, {fault:?}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), first).await;
            damage_file(&main_file(root.path())).unwrap();
            chosen_and_killed(root.path(), first, request, fault).await;
            // Not only until the next start.
            for number in 0..2 {
                let store = match number {
                    0 => start_after(root.path(), second, fault),
                    _ => start(root.path(), alpha(second)),
                };
                let handle = ready(&store, "alpha").await;
                assert!(bodies(&handle, "alpha").await.is_empty(), "{case}");
                let health = store.health();
                let record = health.last_recovery.unwrap();
                assert_eq!(record.deleted, deletes, "{case}, start {number}");
                assert_eq!(record.chosen, Some(request), "{case}");
                assert_eq!(record.moved_aside.is_empty(), deletes, "{case}");
                let left = holding(root.path(), SECRET);
                assert_eq!(left.len(), usize::from(!deletes), "{case}, start {number}");
                assert!(left.iter().all(|path| health.set_aside.contains(path)));
                assert!(store.shutdown(SOON).await);
            }
        }
    }
}

/// The other way round: the damaged file is deleted already when the new one
/// cannot be made, and now the person would rather have kept it. The report does
/// not say that it was.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_deleted_is_not_reported_as_kept() {
    let copies = Copies::AskEachTime;
    let root = tempfile::tempdir().unwrap();
    with_secret(root.path(), copies).await;
    damage_file(&main_file(root.path())).unwrap();
    let obstacle = root.path().join("she3list.alpha.db.new");
    std::fs::create_dir(&obstacle).unwrap();
    let mut config = config(root.path());
    (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
    let store = Store::start(config, alpha(copies));
    let found = broken(&store, "alpha").await;
    let request = Request::DeleteAndStartEmpty;
    let failed = answer(&store, "alpha", found.found_ms, request).await;
    assert!(matches!(failed, Err(NotDone::StillBroken(_))), "{failed:?}");
    assert_eq!(holding(root.path(), SECRET), [] as [PathBuf; 0]);
    std::fs::remove_dir(&obstacle).unwrap();
    choose(&store, "alpha", Request::StartEmpty).await;
    let record = store.health().last_recovery.unwrap();
    assert_eq!(record.chosen, Some(Request::StartEmpty));
    assert!(
        record.deleted && record.moved_aside.is_empty(),
        "{record:?}"
    );
}

/// Without the note that a person is asked, nothing would protect the file at
/// the next start. So he is asked only once it is written.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_asked_before_that_is_written_down() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let faults = Faults::default();
        faults.always(Fault::CheckPanics);
        faults.always(Fault::Question);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
        let namespace = store.namespace("alpha");
        until("it says why", || {
            let why = namespace.ready().err().unwrap();
            assert_eq!(namespace.broken(), None, "{copies:?}: {why}");
            why.detail.contains("cannot be written down")
        })
        .await;
        let note = root.path().join("she3list.alpha.asked");
        assert!(!note.exists());
        faults.clear();
        faults.always(Fault::CheckPanics);
        broken(&store, "alpha").await;
        assert!(note.exists());
        faults.clear();
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{copies:?}");
        assert!(!note.exists());
    }
}

/// Somebody puts another file in the place of the database just when the store
/// opens it: after the check, or when it is open already. Nobody may use the one
/// that has gone, and the other one has not been checked, so it is looked at
/// again. The copies from before are still there for the person.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_replaced_during_the_opening_is_not_used() {
    let copies = Copies::AskEachTime;
    for (fault, way) in [
        (Fault::ReplaceBeforeOpening, None),
        (
            Fault::ReplaceBeforeOpening,
            Some(Fault::ByDeletingAndCopying),
        ),
        (Fault::ReplaceBeforeOpening, Some(Fault::ByCopyingOver)),
        (Fault::ReplaceAfterOpening, None),
        (
            Fault::ReplaceAfterOpening,
            Some(Fault::ByDeletingAndCopying),
        ),
    ] {
        for garbage in [true, false] {
            let case = format!("{fault:?} {way:?}, garbage {garbage}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), Copies::Snapshots).await;
            let store = start(root.path(), alpha(Copies::Snapshots));
            ready(&store, "alpha").await;
            store.snapshot().await.result.unwrap();
            assert!(store.shutdown(SOON).await);
            let main = main_file(root.path());
            let other = root.path().join("she3list.alpha.db.other");
            if garbage {
                std::fs::write(&other, "not a database".repeat(1000)).unwrap();
            } else {
                // The engine opens this one without complaint.
                std::fs::copy(&main, &other).unwrap();
                damage_file(&other).unwrap();
            }
            let theirs = std::fs::read(&other).unwrap();

            let faults = Faults::default();
            way.into_iter().for_each(|way| faults.once(way));
            faults.once(fault);
            let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
            let namespace = store.namespace("alpha");
            looked_at(&store).await;
            let found = namespace
                .broken()
                .unwrap_or_else(|| panic!("{case}: ready"));
            assert_eq!(found.problem, Problem::Damaged, "{case}");
            assert!(found.offers(Request::RestoreSnapshot), "{case}");
            assert!(std::fs::read(&main).unwrap() == theirs, "{case}");
            let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
            assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{case}");
        }
    }
}

async fn looked_at(store: &Store) {
    let namespace = store.namespace("alpha");
    until("it is opened or a person is asked", || {
        namespace.broken().is_some() || namespace.ready().is_ok()
    })
    .await;
}

/// What somebody else has put in the place of the database.
const THEIRS: &str = "what the person put back";

/// A sound database with their rows, as one file.
async fn a_backup(copies: Copies) -> Vec<u8> {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha(copies));
    let handle = ready(&store, "alpha").await;
    let rows = (0..300).map(|index| format!("{THEIRS} {index} {}", "x".repeat(300)));
    add_many(&handle, "alpha", rows).await;
    assert!(store.shutdown(SOON).await);
    let main = main_file(root.path());
    fold(&main);
    std::fs::read(main).unwrap()
}

/// A directory with files and directories in it.
fn copy_all(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let copy = to.join(path.file_name().unwrap());
        if path.is_dir() {
            std::fs::create_dir(&copy).unwrap();
            copy_all(&path, &copy);
        } else {
            std::fs::copy(&path, &copy).unwrap();
        }
    }
}

fn other(root: &Path) -> PathBuf {
    root.join("she3list.alpha.db.other")
}

/// How a file can take the place of another. `None`: it is renamed.
const WAYS: [Option<Fault>; 3] = [
    None,
    Some(Fault::ByDeletingAndCopying),
    Some(Fault::ByCopyingOver),
];

/// The database is found damaged, and while the store is about to replace it,
/// somebody puts a sound one in its place. Nobody has judged that one, so it is
/// neither deleted nor set aside, also if the process dies meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_came_after_the_check_is_not_replaced() {
    let cases = [
        (Copies::Never, None),
        (Copies::OnlyDamaged, None),
        (Copies::AskEachTime, Some(Request::DeleteAndStartEmpty)),
        (Copies::AskEachTime, Some(Request::StartEmpty)),
        (Copies::Snapshots, Some(Request::RestoreSnapshot)),
    ];
    let moments = [
        (Fault::ReplaceBeforeReplacing, WAYS[0], false),
        (Fault::ReplaceBeforeReplacing, WAYS[1], false),
        (Fault::ReplaceWhileReplacing, WAYS[1], false),
        (Fault::ReplaceWhileReplacing, WAYS[2], false),
        (Fault::ReplaceWhileReplacing, WAYS[0], true),
    ];
    for (copies, request) in cases {
        let theirs = a_backup(copies).await;
        let damaged = tempfile::tempdir().unwrap();
        with_secret(damaged.path(), copies).await;
        damage_file(&main_file(damaged.path())).unwrap();
        for (moment, way, dies) in moments {
            let case = format!("{copies:?} {request:?} {moment:?} {way:?}, dies {dies}");
            let root = tempfile::tempdir().unwrap();
            copy_all(damaged.path(), root.path());
            std::fs::write(other(root.path()), &theirs).unwrap();
            let faults = Faults::default();
            way.into_iter().for_each(|way| faults.once(way));
            faults.once(moment);
            if dies {
                faults.once(Fault::RecoveryPanicsBetweenFiles);
            }
            let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
            if let Some(request) = request {
                let found = broken(&store, "alpha").await;
                // He hears that it is open again, or is asked again.
                let _ = answer(&store, "alpha", found.found_ms, request).await;
            }
            let handle = ready(&store, "alpha").await;
            let rows = bodies(&handle, "alpha").await;
            let sound = rows.iter().filter(|row| row.starts_with(THEIRS)).count();
            assert_eq!((rows.len(), sound), (300, 300), "{case}");
            let health = store.health();
            assert_eq!(health.last_recovery, None, "{case}");
            assert!(health.set_aside.is_empty(), "{case}: {health:?}");
            assert!(store.shutdown(SOON).await);
        }
    }
}

/// The same for a file that nobody can judge now. Whoever has chosen something
/// for the first one is asked about this one, and the next start finds it sound.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_is_void_for_a_file_that_came_after_it() {
    for (copies, request) in [
        (Copies::AskEachTime, Request::DeleteAndStartEmpty),
        (Copies::OnlyDamaged, Request::StartEmpty),
        (Copies::Never, Request::StartEmpty),
    ] {
        let theirs = a_backup(copies).await;
        for moment in [Fault::ReplaceBeforeReplacing, Fault::ReplaceWhileReplacing] {
            let case = format!("{copies:?} {request:?} {moment:?}");
            let root = tempfile::tempdir().unwrap();
            with_secret(root.path(), copies).await;
            let faults = Faults::default();
            // Whatever was laid down, only a person may give up such a file.
            faults.always(Fault::CheckPanics);
            let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
            let found = broken(&store, "alpha").await;
            std::fs::write(other(root.path()), &theirs).unwrap();
            faults.once(moment);
            let failed = answer(&store, "alpha", found.found_ms, request).await;
            assert!(failed.is_err(), "{case}");
            assert!(store.shutdown(SOON).await);

            let store = start(root.path(), alpha(copies));
            let handle = ready(&store, "alpha").await;
            assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{case}");
            assert!(holding(root.path(), THEIRS) == [main_file(root.path())]);
            assert_eq!(store.health().last_recovery, None, "{case}");
        }
    }
}

/// A report may have been written by anybody. Nothing below `snapshots/` is
/// deleted because of it, and least of all where a link leads to.
#[tokio::test(flavor = "multi_thread")]
async fn no_report_leads_through_a_link() {
    let copies = Copies::Never;
    let root = tempfile::tempdir().unwrap();
    with_secret(root.path(), copies).await;
    damage_file(&main_file(root.path())).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let name = "she3list.alpha-7.db.unreadable-8";
    std::fs::write(elsewhere.path().join(name), "a letter").unwrap();
    let snapshots = root.path().join("snapshots");
    let _ = std::fs::remove_dir_all(&snapshots);
    std::os::unix::fs::symlink(elsewhere.path(), &snapshots).unwrap();
    let report = format!(
        "at_ms=5\nreason=x\nmoved_aside={}\n",
        snapshots.join(name).display()
    );
    std::fs::write(root.path().join("she3list.alpha.recovering"), report).unwrap();
    let store = start(root.path(), alpha(copies));
    ready(&store, "alpha").await;
    assert!(elsewhere.path().join(name).exists());
}

/// The store ends, and somebody puts a backup in the place of the database, as
/// one file. That is what is there then, and not what the log of the old one
/// makes of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_is_what_it_was() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let theirs = a_backup(copies).await;
        for way in WAYS {
            let root = tempfile::tempdir().unwrap();
            let store = start(root.path(), alpha(copies));
            add(&ready(&store, "alpha").await, "alpha", SECRET)
                .await
                .unwrap();
            assert!(store.shutdown(SOON).await);
            put(way, &theirs, &main_file(root.path()));
            let store = start(root.path(), alpha(copies));
            let handle = ready(&store, "alpha").await;
            let rows = bodies(&handle, "alpha").await;
            let sound = rows.iter().filter(|row| row.starts_with(THEIRS)).count();
            assert_eq!((rows.len(), sound), (300, 300), "{copies:?} {way:?}");
        }
    }
}

/// Give a file the place of another in one of the `WAYS`.
fn put(way: Option<Fault>, contents: &[u8], place: &Path) {
    match way {
        None => {
            let backup = place.with_extension("backup");
            std::fs::write(&backup, contents).unwrap();
            std::fs::rename(backup, place).unwrap();
            return;
        }
        Some(Fault::ByDeletingAndCopying) => std::fs::remove_file(place).unwrap(),
        Some(_) => {}
    }
    std::fs::write(place, contents).unwrap();
}

/// A database whose process was killed, with the secret in the log.
async fn killed(root: &Path, copies: Copies) {
    killed_with(root, copies, SECRET).await;
}

/// The same with another row in the log.
async fn killed_with(root: &Path, copies: Copies, row: &str) {
    let store = start(root, alpha(copies));
    add(&ready(&store, "alpha").await, "alpha", row)
        .await
        .unwrap();
    end_as_if_killed(store, &main_file(root)).await;
}

/// The process was killed, so the log of the old database is still there when
/// the backup takes its place. It is not read into that, and nothing is thrown
/// away: a person is asked. Without that log, or with its own, the backup is
/// opened, and it is as well if he chooses anything else, because it is sound.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_of_another_database_is_not_read() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let theirs = a_backup(copies).await;
        for way in [None, Some(Fault::ByDeletingAndCopying)] {
            for answer_with in [None, Some(Request::TryAgain), Some(Request::StartEmpty)] {
                let case = format!("{copies:?} {way:?} {answer_with:?}");
                let root = tempfile::tempdir().unwrap();
                killed(root.path(), copies).await;
                let main = main_file(root.path());
                let log = PathBuf::from(format!("{}-wal", main.display()));
                let old = std::fs::read(&log).unwrap();
                put(way, &theirs, &main);
                // Also at the next start.
                for number in 0..2 {
                    let store = start(root.path(), alpha(copies));
                    looked_at(&store).await;
                    let found = store.namespace("alpha").broken();
                    let found = found.unwrap_or_else(|| panic!("{case}, start {number}: ready"));
                    assert_eq!(found.problem, Problem::ForeignLog, "{case}");
                    assert!(found.detail.contains("log"), "{case}: {}", found.detail);
                    assert!(std::fs::read(&main).unwrap() == theirs, "{case}");
                    assert!(std::fs::read(&log).unwrap() == old, "{case}");
                    assert!(store.shutdown(SOON).await);
                }
                let store = start(root.path(), alpha(copies));
                let found = broken(&store, "alpha").await;
                match answer_with {
                    // The store looks again by itself.
                    None => std::fs::remove_file(&log).unwrap(),
                    Some(Request::TryAgain) => {
                        let again = answer(&store, "alpha", found.found_ms, Request::TryAgain);
                        assert!(again.await.is_err(), "{case}");
                        std::fs::remove_file(&log).unwrap();
                    }
                    Some(request) => {
                        let index = PathBuf::from(format!("{}-shm", main.display()));
                        std::fs::write(index, INDEX).unwrap();
                        let done = answer(&store, "alpha", found.found_ms, request).await;
                        assert_eq!(done, Ok(()), "{case}");
                        // Where an empty start deletes the database, it deletes the log too.
                        let kept = holding(root.path(), SECRET);
                        let keeps = usize::from(copies != Copies::Never);
                        assert_eq!(kept.len(), keeps, "{case}: {kept:?}");
                        assert_eq!(foreign_logs(&store), kept, "{case}");
                        assert_eq!(holding(root.path(), INDEX), NOTHING, "{case}");
                    }
                }
                let handle = ready(&store, "alpha").await;
                let rows = bodies(&handle, "alpha").await;
                let sound = rows.iter().filter(|row| row.starts_with(THEIRS)).count();
                assert_eq!((rows.len(), sound), (300, 300), "{case}");
            }
        }
    }
}

/// A database that is put back with the log that belongs to it is opened with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_put_back_with_its_own_log() {
    let copies = Copies::Snapshots;
    for way in WAYS {
        let root = tempfile::tempdir().unwrap();
        killed(root.path(), copies).await;
        let main = main_file(root.path());
        let log = PathBuf::from(format!("{}-wal", main.display()));
        let both = [&main, &log].map(|path| std::fs::read(path).unwrap());
        for (path, contents) in [&main, &log].into_iter().zip(both) {
            put(way, &contents, path);
        }
        let store = start(root.path(), alpha(copies));
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, [SECRET], "{way:?}");
    }
}

/// The person is asked about a damaged database, and copies a backup over it.
/// It is the same file, and still not the one that the log belongs to.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_of_a_damaged_database_is_not_read_into_a_backup() {
    for copies in [Copies::Snapshots, Copies::AskEachTime] {
        let theirs = a_backup(copies).await;
        for (way, restarts) in WAYS.into_iter().flat_map(|way| [(way, false), (way, true)]) {
            let case = format!("{copies:?} {way:?}, restarts {restarts}");
            let root = tempfile::tempdir().unwrap();
            killed(root.path(), copies).await;
            let main = main_file(root.path());
            std::fs::write(&main, "not a database".repeat(1000)).unwrap();
            let mut store = start(root.path(), alpha(copies));
            broken(&store, "alpha").await;
            if restarts {
                assert!(store.shutdown(SOON).await);
                put(way, &theirs, &main);
                store = start(root.path(), alpha(copies));
            } else {
                put(way, &theirs, &main);
            }
            let namespace = store.namespace("alpha");
            until("it is looked at again", || {
                namespace.ready().is_ok()
                    || namespace
                        .broken()
                        .is_some_and(|found| found.detail.contains("log of"))
            })
            .await;
            assert!(namespace.broken().is_some(), "{case}: ready");
            assert!(std::fs::read(&main).unwrap() == theirs, "{case}");
            std::fs::remove_file(format!("{}-wal", main.display())).unwrap();
            let handle = ready(&store, "alpha").await;
            let rows = bodies(&handle, "alpha").await;
            let sound = rows.iter().filter(|row| row.starts_with(THEIRS)).count();
            assert_eq!((rows.len(), sound), (300, 300), "{case}");
        }
    }
}

/// The log beside another file is still that of the first one. If that comes
/// back, they are opened together, and the last writes are there.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_comes_back_finds_its_log() {
    let copies = Copies::Snapshots;
    let theirs = a_backup(copies).await;
    let root = tempfile::tempdir().unwrap();
    killed(root.path(), copies).await;
    let main = main_file(root.path());
    let away = root.path().join("away");
    std::fs::rename(&main, &away).unwrap();
    std::fs::write(&main, theirs).unwrap();
    let store = start(root.path(), alpha(copies));
    broken(&store, "alpha").await;
    std::fs::rename(&away, &main).unwrap();
    let handle = ready(&store, "alpha").await;
    assert_eq!(bodies(&handle, "alpha").await, [SECRET]);
}

/// Nobody was asked about an empty start, and the process was killed before that
/// had touched anything. Then a person is asked, and somebody deletes the file.
/// The question is still open.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_outlives_the_file_it_is_about() {
    for copies in WITHOUT {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        damage_file(&main).unwrap();
        let faults = Faults::default();
        faults.once(Fault::RecoveryPanicsAtTheStart);
        let mut config = config(root.path()).with_faults(&faults);
        config.retry = Duration::from_secs(60);
        let store = Store::start(config, alpha(copies));
        let report = root.path().join("she3list.alpha.recovering");
        until("it has begun", || report.exists()).await;
        assert!(store.shutdown(SOON).await);

        let faults = Faults::default();
        faults.always(Fault::CheckPanics);
        let store = Store::start(
            common::config(root.path()).with_faults(&faults),
            alpha(copies),
        );
        broken(&store, "alpha").await;
        assert!(store.shutdown(SOON).await);
        std::fs::remove_file(&main).unwrap();
        let store = start(root.path(), alpha(copies));
        looked_at(&store).await;
        let found = store.namespace("alpha").broken();
        assert_eq!(found.map(|found| found.problem), Some(Problem::Missing));
        choose(&store, "alpha", Request::StartEmpty).await;
    }
}

/// The file is replaced while it is in use, and the store ends before it has
/// noticed. What was written last is in the log, and is not thrown away: the next
/// start asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_just_before_the_end_is_asked_about() {
    let copies = Copies::Snapshots;
    let theirs = a_backup(copies).await;
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.poll = Duration::from_secs(60);
    let store = Store::start(config, alpha(copies));
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", SECRET).await.unwrap();
    put(None, &theirs, &main_file(root.path()));
    assert!(store.shutdown(SOON).await);
    assert_eq!(holding(root.path(), SECRET).len(), 1);
    let store = start(root.path(), alpha(copies));
    let found = broken(&store, "alpha").await;
    assert!(found.detail.contains("log"), "{found:?}");
    assert!(std::fs::read(main_file(root.path())).unwrap() == theirs);
}

/// Somebody deletes the log and copies a backup over the database while that is in
/// use. It is the same file, so only its looks say that it is not the database any
/// more. What the engine still has of the old log is not put over the backup.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_is_not_saved_into_a_backup() {
    let copies = Copies::Snapshots;
    let theirs = a_backup(copies).await;
    for ends in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut slow = config(root.path());
        slow.poll = Duration::from_secs(600);
        let mut store = Store::start(slow, alpha(copies));
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", SECRET).await.unwrap();
        let main = main_file(root.path());
        std::fs::remove_file(format!("{}-wal", main.display())).unwrap();
        put(Some(Fault::ByCopyingOver), &theirs, &main);
        if ends {
            assert!(store.shutdown(SOON).await);
            store = start(root.path(), alpha(copies));
        } else {
            assert!(add(&handle, "alpha", "refused").await.is_err());
        }
        broken(&store, "alpha").await;
        assert!(std::fs::read(&main).unwrap() == theirs, "ends: {ends}");
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        let rows = bodies(&handle, "alpha").await;
        let sound = rows.iter().filter(|row| row.starts_with(THEIRS)).count();
        assert_eq!((rows.len(), sound), (300, 300), "ends: {ends}");
    }
}

/// Where damage starts empty without a question, a missing log is asked about all the
/// same: the database is there and sound, and only older than it should be.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_empty_because_its_log_is_missing() {
    for copies in NO_SNAPSHOTS {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        killed(root.path(), copies).await;
        let main = main_file(root.path());
        std::fs::remove_file(format!("{}-wal", main.display())).unwrap();
        let before = std::fs::read(&main).unwrap();
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::MissingLog, "{copies:?}");
        assert!(std::fs::read(&main).unwrap() == before, "{copies:?}");
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{copies:?}");
    }
}

/// The file beside the database that the engine reads as its log.
fn log_of(main: &Path) -> PathBuf {
    PathBuf::from(format!("{}-wal", main.display()))
}

/// Every way to answer that would replace a database.
fn answers(copies: Copies) -> Vec<Request> {
    let mut all = replacements(copies);
    all.retain(|request| *request != Request::RestoreSnapshot);
    all
}

/// The engine fails on the file, and that is what somebody answers. The look before anything
/// is replaced finds something else: only the log is missing, or the file is damaged. Nobody
/// has chosen anything for that, so the answer is void and the new question is put.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_is_only_for_the_problem_it_was_given_to() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        for (answer_with, dies) in answers(copies)
            .into_iter()
            .flat_map(|request| [(request, false), (request, true)])
        {
            for now in [Problem::MissingLog, Problem::Damaged] {
                let case = format!("{copies:?} {answer_with:?} {now:?}, dies {dies}");
                let root = tempfile::tempdir().unwrap();
                with_secret(root.path(), copies).await;
                killed_with(root.path(), copies, "last").await;
                let main = main_file(root.path());
                if now == Problem::MissingLog {
                    std::fs::remove_file(log_of(&main)).unwrap();
                }
                let before = std::fs::read(&main).unwrap();
                let faults = Faults::default();
                let mut slow = config(root.path()).with_faults(&faults);
                // It does not look again by itself before the answer.
                slow.retry = Duration::from_secs(60);
                let again = slow.clone();
                (0..3).for_each(|_| faults.once(Fault::CheckPanics));
                let mut store = Store::start(slow, alpha(copies));
                let found = broken(&store, "alpha").await;
                assert_eq!(found.problem, Problem::Unclear, "{case}");
                if dies {
                    // The choice is written down, and the process that finds it is another.
                    (0..3).for_each(|_| faults.once(Fault::CheckPanics));
                    faults.once(Fault::RecoveryPanicsAtTheStart);
                }
                if now == Problem::Damaged && !dies {
                    faults.always(Fault::CheckErrs);
                }
                let answered = answer(&store, "alpha", found.found_ms, answer_with).await;
                assert!(answered.is_err(), "{case}: {answered:?}");
                if dies {
                    assert!(store.shutdown(SOON).await);
                    if now == Problem::Damaged {
                        faults.always(Fault::CheckErrs);
                    }
                    store = Store::start(again, alpha(copies));
                }
                looked_at(&store).await;
                let open = store.namespace("alpha").broken();
                let open = open.unwrap_or_else(|| panic!("{case}: nobody is asked"));
                assert_eq!(open.problem, now, "{case}");
                assert_ne!(open.found_ms, found.found_ms, "{case}");
                assert!(std::fs::read(&main).unwrap() == before, "{case}");
                faults.clear();
                let handle = choose(&store, "alpha", Request::TryAgain).await;
                let rows = bodies(&handle, "alpha").await;
                let last = usize::from(now == Problem::Damaged);
                assert_eq!(rows.len(), 300 + last, "{case}");
                assert_eq!(store.health().last_recovery, None, "{case}");
            }
        }
    }
}

/// The engine fails on a file whose log is missing as well, and a person wants to try again.
/// That it can be opened by then is no reason to open it: nobody has told him yet what is
/// missing in it.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_tries_again_hears_that_the_log_is_missing() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        killed_with(root.path(), copies, "last").await;
        std::fs::remove_file(log_of(&main_file(root.path()))).unwrap();
        let faults = Faults::default();
        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
        let mut slow = config(root.path()).with_faults(&faults);
        slow.retry = Duration::from_secs(60);
        let store = Store::start(slow, alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Unclear, "{copies:?}");
        let answered = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
        let Err(NotDone::StillBroken(open)) = answered else {
            panic!("{copies:?}: {answered:?}, and nobody has said what is missing");
        };
        assert_eq!(open.problem, Problem::MissingLog, "{copies:?}");
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{copies:?}");
    }
}

/// Somebody has made a directory where the engine keeps a file, with something in it, or a
/// link to one. That
/// says nothing about the database, so nobody is asked about it and nothing is replaced, also
/// if the database is missing or an answer is open. The store removes no directory that it has
/// not made, and goes on when this one is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_in_the_way_is_left_alone() {
    side_by_side(
        [Copies::Snapshots]
            .into_iter()
            .chain(NO_SNAPSHOTS)
            .flat_map(|copies| {
                let directories = ["-wal", "-shm", "-tshm"].map(|side| (copies, side, false));
                directories.into_iter().chain([(copies, "-shm", true)])
            })
            .map(|(copies, side, link)| {
                one_a_directory_in_the_way_is_left_alone(copies, side, link)
            }),
    )
    .await;
}

async fn one_a_directory_in_the_way_is_left_alone(copies: Copies, side: &'static str, link: bool) {
    for wrong in ["nothing", "missing", "asked"] {
        if link && wrong == "missing" {
            // Nobody has to open it to know that the database is gone.
            continue;
        }
        let kind = if link { "a link" } else { "a directory" };
        let case = format!("{copies:?} {side}, {kind}, {wrong}");
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), copies).await;
        let main = main_file(root.path());
        let place = PathBuf::from(format!("{}{side}", main.display()));
        let in_the_way = || {
            let _ = std::fs::remove_file(&place);
            let made = if link {
                root.path().join("elsewhere")
            } else {
                place.clone()
            };
            std::fs::create_dir(&made).unwrap();
            std::fs::write(made.join("letter"), "a letter").unwrap();
            if link {
                std::os::unix::fs::symlink(&made, &place).unwrap();
            }
        };
        let faults = Faults::default();
        let mut settings = config(root.path()).with_faults(&faults);
        let away = root.path().join("away");
        let store;
        match wrong {
            "asked" => {
                settings.retry = Duration::from_secs(1);
                faults.always(Fault::CheckPanics);
                store = Store::start(settings, alpha(copies));
                let found = broken(&store, "alpha").await;
                in_the_way();
                faults.clear();
                let request = answers(copies)[0];
                let answered = answer(&store, "alpha", found.found_ms, request).await;
                assert!(answered.is_err(), "{case}");
            }
            _ => {
                if wrong == "missing" {
                    std::fs::rename(&main, &away).unwrap();
                }
                in_the_way();
                store = Store::start(settings, alpha(copies));
            }
        }
        let namespace = store.namespace("alpha");
        let why = || namespace.ready().err().map(|error| error.why);
        until(&format!("{case}: it is not available"), || {
            why() == Some(store::Why::Waiting(store::Waiting::Unavailable))
        })
        .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let error = namespace.ready().err().unwrap();
        assert!(error.detail.contains(side), "{case}: {error}");
        assert_eq!(namespace.broken(), None, "{case}");
        assert_eq!(store.health().last_recovery, None, "{case}");
        let letter = std::fs::read_to_string(place.join("letter"));
        assert_eq!(letter.unwrap(), "a letter", "{case}");

        if wrong == "missing" {
            std::fs::rename(&away, &main).unwrap();
        }
        if link {
            std::fs::remove_file(&place).unwrap();
        } else {
            std::fs::remove_dir_all(&place).unwrap();
        }
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{case}");
    }
}

/// What the engine keeps beside a log holds nothing that is not in that.
const INDEX: &str = "what the engine has made for that log";

/// Where the logs are that the store has set aside.
fn foreign_logs(store: &Store) -> Vec<PathBuf> {
    let logs = store.health().files.remove(0).foreign_logs;
    logs.into_iter().map(|log| log.path).collect()
}

/// The log is moved away after a kill, somebody goes on without it, and then it comes back.
/// By now it belongs to an earlier state of the database. It is not read, and as it holds
/// what is nowhere else, it gets another name, and stays when a database is set aside later.
/// But who chooses to delete deletes it too, at once or with the next database.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_comes_back_too_late_is_not_read_and_kept_until_somebody_deletes() {
    for (copies, answer_with) in [
        (Copies::Snapshots, Request::StartEmpty),
        (Copies::OnlyDamaged, Request::StartEmpty),
        (Copies::Never, Request::StartEmpty),
        (Copies::AskEachTime, Request::StartEmpty),
        (Copies::AskEachTime, Request::DeleteAndStartEmpty),
    ] {
        for (writes, killed_again, touched) in [
            (false, false, false),
            (true, false, false),
            (true, true, false),
            // Somebody else has written into the database since, so it looks like one that was
            // put back together with its log.
            (true, false, true),
        ] {
            let case = format!("{copies:?} {answer_with:?} {writes} {killed_again} {touched}");
            let deletes = copies == Copies::Never || answer_with == Request::DeleteAndStartEmpty;
            let root = tempfile::tempdir().unwrap();
            killed(root.path(), copies).await;
            let main = main_file(root.path());
            let away = root.path().join("away");
            std::fs::rename(log_of(&main), &away).unwrap();
            let old = std::fs::read(&away).unwrap();
            let store = start(root.path(), alpha(copies));
            let handle = choose(&store, "alpha", Request::TryAgain).await;
            if writes {
                add(&handle, "alpha", "after").await.unwrap();
            }
            if killed_again {
                end_as_if_killed(store, &main).await;
            } else {
                assert!(store.shutdown(SOON).await);
            }
            if touched {
                std::fs::write(&main, std::fs::read(&main).unwrap()).unwrap();
            }
            std::fs::rename(&away, log_of(&main)).unwrap();

            let store = start(root.path(), alpha(copies));
            looked_at(&store).await;
            let found = store.namespace("alpha").broken();
            let found = found.unwrap_or_else(|| panic!("{case}: it was read"));
            assert_eq!(found.problem, Problem::ForeignLog, "{case}");
            assert!(std::fs::read(log_of(&main)).unwrap() == old, "{case}");
            let answered = answer(&store, "alpha", found.found_ms, answer_with).await;
            if killed_again {
                // Its own log was under that name, and is gone. He has not heard of that.
                assert!(answered.is_err(), "{case}");
                let found = broken(&store, "alpha").await;
                assert_eq!(found.problem, Problem::MissingLog, "{case}");
                choose(&store, "alpha", Request::TryAgain).await;
            } else {
                assert_eq!(answered, Ok(()), "{case}");
            }
            let handle = ready(&store, "alpha").await;
            let there: &[&str] = if writes && !killed_again {
                &["after"]
            } else {
                &[]
            };
            assert_eq!(bodies(&handle, "alpha").await, there, "{case}");
            assert_eq!(store.health().last_recovery, None, "{case}");
            let kept = holding(root.path(), SECRET);
            assert_eq!(kept.len(), usize::from(!deletes), "{case}: {kept:?}");
            if let Some(kept) = kept.first() {
                assert!(std::fs::read(kept).unwrap() == old, "{case}");
            }
            assert_eq!(store.health().set_aside, kept, "{case}");
            assert_eq!(foreign_logs(&store), kept, "{case}");
            assert!(store.shutdown(SOON).await);
            if deletes {
                continue;
            }

            // It is there at the next start too, and when a database is replaced that is kept.
            let asks = matches!(copies, Copies::Snapshots | Copies::AskEachTime);
            damage_file(&main).unwrap();
            let store = start(root.path(), alpha(copies));
            if asks {
                choose(&store, "alpha", answer_with).await;
            }
            ready(&store, "alpha").await;
            assert!(store.health().last_recovery.is_some(), "{case}");
            assert_eq!(holding(root.path(), SECRET), kept, "{case}");
            assert!(store.shutdown(SOON).await);

            // And not any more when somebody chooses to delete.
            if copies == Copies::AskEachTime {
                damage_file(&main).unwrap();
                let store = start(root.path(), alpha(copies));
                choose(&store, "alpha", Request::DeleteAndStartEmpty).await;
                assert_eq!(holding(root.path(), SECRET), NOTHING, "{case}");
                assert_eq!(foreign_logs(&store), NOTHING, "{case}");
            }
        }
    }
}

/// The same when the database beside it is damaged or gone by then, and begins empty with or
/// without a question. Where the database is deleted, nothing that was in the log is left.
#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_log_is_deleted_with_the_database() {
    for (copies, wrong) in [Copies::Never, Copies::AskEachTime]
        .into_iter()
        .flat_map(|copies| ["damaged", "missing"].map(|wrong| (copies, wrong)))
    {
        let case = format!("{copies:?}, {wrong}");
        let root = tempfile::tempdir().unwrap();
        killed(root.path(), copies).await;
        let main = main_file(root.path());
        let away = root.path().join("away");
        std::fs::rename(log_of(&main), &away).unwrap();
        let store = start(root.path(), alpha(copies));
        choose(&store, "alpha", Request::TryAgain).await;
        assert!(store.shutdown(SOON).await);
        std::fs::rename(&away, log_of(&main)).unwrap();
        if wrong == "missing" {
            std::fs::remove_file(&main).unwrap();
        } else {
            std::fs::write(&main, "not a database".repeat(1000)).unwrap();
        }
        let store = start(root.path(), alpha(copies));
        let namespace = store.namespace("alpha");
        until(&format!("{case}: it begins empty"), || {
            if let Some(found) = namespace.broken() {
                // The question about the log comes first, and then the one about the database.
                let namespace = namespace.clone();
                tokio::spawn(async move {
                    let request = match found.copies {
                        Copies::AskEachTime => Request::DeleteAndStartEmpty,
                        _ => Request::StartEmpty,
                    };
                    let _ = namespace.recover(found.found_ms, request).await;
                });
            }
            store.health().last_recovery.is_some() && namespace.ready().is_ok()
        })
        .await;
        let health = store.health();
        assert!(health.last_recovery.unwrap().deleted, "{case}");
        assert_eq!(holding(root.path(), SECRET), NOTHING, "{case}");
        assert_eq!(foreign_logs(&store), NOTHING, "{case}");
    }
}

/// Whoever has data that are worth no question goes on without a log that is not the one of the
/// database. Nothing is replaced: the log is set aside and the database used as it is. To try
/// again is not that, so a person who only looks again keeps both files as they are.
#[tokio::test(flavor = "multi_thread")]
async fn to_go_on_without_a_foreign_log_replaces_nothing() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let theirs = a_backup(copies).await;
        for beside in ["the next state", "another one", "one without its log"] {
            let case = format!("{copies:?}, {beside}");
            let root = tempfile::tempdir().unwrap();
            killed(root.path(), copies).await;
            let main = main_file(root.path());
            let (log, away) = (log_of(&main), root.path().join("away"));
            if beside == "another one" {
                put(Some(Fault::ByDeletingAndCopying), &theirs, &main);
            } else {
                std::fs::rename(&log, &away).unwrap();
                let store = start(root.path(), alpha(copies));
                let handle = choose(&store, "alpha", Request::TryAgain).await;
                add(&handle, "alpha", "after").await.unwrap();
                if beside == "the next state" {
                    assert!(store.shutdown(SOON).await);
                } else {
                    end_as_if_killed(store, &main).await;
                }
                std::fs::rename(&away, &log).unwrap();
            }
            let before = [&main, &log].map(|path| std::fs::read(path).unwrap());

            let store = start(root.path(), alpha(copies));
            let found = broken(&store, "alpha").await;
            assert_eq!(found.problem, Problem::ForeignLog, "{case}");
            let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
            assert!(again.is_err(), "{case}");
            let now = [&main, &log].map(|path| std::fs::read(path).unwrap());
            assert!(now == before, "{case}: to try again has changed something");

            let found = broken(&store, "alpha").await;
            let namespace = store.namespace("alpha");
            let mut gone_on = namespace.go_on_without_log(found.found_ms).await;
            if beside == "one without its log" {
                let Err(NotDone::StillBroken(next)) = gone_on else {
                    panic!("{case}: {gone_on:?}, and its own log is missing");
                };
                assert_eq!(next.problem, Problem::MissingLog, "{case}");
                gone_on = namespace.go_on_without_log(next.found_ms).await;
            }
            assert_eq!(gone_on, Ok(()), "{case}");
            let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
            match beside {
                "the next state" => assert_eq!(rows, ["after"], "{case}"),
                "another one" => assert_eq!(rows.len(), 300, "{case}"),
                _ => assert_eq!(rows, [""; 0], "{case}"),
            }
            assert_eq!(store.health().last_recovery, None, "{case}");
            // The database that it belonged to is gone, and nothing of that may be kept.
            let goes = copies == Copies::Never && beside == "another one";
            let kept = foreign_logs(&store);
            assert_eq!(kept.len(), usize::from(!goes), "{case}: {kept:?}");
            assert_eq!(holding(root.path(), SECRET), kept, "{case}");
        }
    }
}

/// It is an answer about a log, and to try again for everything else.
#[tokio::test(flavor = "multi_thread")]
async fn to_go_on_without_a_log_is_no_answer_to_damage() {
    let root = tempfile::tempdir().unwrap();
    with_secret(root.path(), Copies::AskEachTime).await;
    let main = main_file(root.path());
    damage_file(&main).unwrap();
    let before = std::fs::read(&main).unwrap();
    let store = start(root.path(), alpha(Copies::AskEachTime));
    let found = broken(&store, "alpha").await;
    let namespace = store.namespace("alpha");
    let gone_on = namespace.go_on_without_log(found.found_ms).await;
    let Err(NotDone::StillBroken(open)) = gone_on else {
        panic!("{gone_on:?}");
    };
    assert_eq!(open.problem, Problem::Damaged);
    assert!(std::fs::read(&main).unwrap() == before);
    assert_eq!(store.health().last_recovery, None);
}

/// A log with this in it that was written last and set aside so long ago.
fn set_aside_before(main: &Path, age: Duration, text: &str) -> PathBuf {
    let path = set_aside_at(main, std::time::SystemTime::now() - age);
    std::fs::write(&path, text).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    let written = std::time::SystemTime::now() - age - Duration::from_secs(1);
    file.set_modified(written).unwrap();
    path
}

fn set_aside_at(main: &Path, time: std::time::SystemTime) -> PathBuf {
    let since = time.duration_since(std::time::UNIX_EPOCH).unwrap();
    PathBuf::from(format!(
        "{}.foreign-{}-wal",
        main.display(),
        since.as_millis()
    ))
}

/// Where nothing may be kept, a log that was set aside goes with the database that it lay
/// beside, whatever takes the place of that, and nobody is asked.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_set_aside_outlives_a_database_that_may_not_be_kept() {
    let copies = Copies::Never;
    let theirs = a_backup(copies).await;
    for wrong in ["damaged", "missing", "another one"] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        with_secret(root.path(), copies).await;
        let aside = set_aside_before(&main, Duration::from_secs(60), SECRET);
        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        assert_eq!(
            foreign_logs(&store),
            std::slice::from_ref(&aside),
            "{wrong}"
        );
        assert!(store.shutdown(SOON).await);
        match wrong {
            "damaged" => damage_file(&main).unwrap(),
            "missing" => std::fs::remove_file(&main).unwrap(),
            _ => put(Some(Fault::ByDeletingAndCopying), &theirs, &main),
        }
        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        assert_eq!(holding(root.path(), SECRET), NOTHING, "{wrong}");
    }
}

/// The engine fails on the database, and while the question about that is open somebody sets
/// its time anew, or puts the same bytes there once more. That is no other database, so its log
/// is still its own: it is read, and nobody hears that it is foreign.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_the_same_bytes_keeps_its_log() {
    for (copies, how) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| ["another time", "copied over", "replaced"].map(|how| (copies, how)))
    {
        let case = format!("{copies:?}, {how}");
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let store = start(root.path(), alpha(copies));
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "in the database").await.unwrap();
        assert!(store.shutdown(SOON).await);
        killed_with(root.path(), copies, "only in the log").await;

        let faults = Faults::default();
        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
        let mut slow = config(root.path()).with_faults(&faults);
        slow.retry = Duration::from_secs(60);
        let store = Store::start(slow, alpha(copies));
        assert_eq!(broken(&store, "alpha").await.problem, Problem::Unclear);
        let bytes = std::fs::read(&main).unwrap();
        match how {
            "another time" => {
                let file = std::fs::File::options().write(true).open(&main).unwrap();
                let hour = Duration::from_secs(60 * 60);
                file.set_modified(std::time::SystemTime::now() - hour)
                    .unwrap();
            }
            "copied over" => put(Some(Fault::ByCopyingOver), &bytes, &main),
            _ => put(None, &bytes, &main),
        }
        assert!(store.shutdown(SOON).await);

        let store = start(root.path(), alpha(copies));
        looked_at(&store).await;
        // As the history of the apps answers by itself.
        let namespace = store.namespace("alpha");
        if let Some(found) = namespace.broken() {
            let _ = namespace.go_on_without_log(found.found_ms).await;
        }
        let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
        assert_eq!(rows, ["in the database", "only in the log"], "{case}");
        assert_eq!(foreign_logs(&store), NOTHING, "{case}");
        assert!(!store.health().files[0].without_log, "{case}");
    }
}

/// A known left-over, not a wish: nobody has been asked anything yet when the same bytes are
/// put there as a new file, so nobody has noted them, and the store takes that for another
/// database. Where nothing may be kept, the answer then deletes the log with the last change
/// that was confirmed. All that is right is that the store says so. Whoever closes this changes
/// this test and its place in DECISIONS.md.
#[tokio::test(flavor = "multi_thread")]
async fn known_left_over_the_same_bytes_as_a_new_file_cost_the_log_where_nothing_is_kept() {
    let copies = Copies::Never;
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path());
    let store = start(root.path(), alpha(copies));
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "in the database").await.unwrap();
    assert!(store.shutdown(SOON).await);
    killed_with(root.path(), copies, "only in the log").await;
    put(None, &std::fs::read(&main).unwrap(), &main);

    let store = start(root.path(), alpha(copies));
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::ForeignLog);
    // As the history of the apps answers by itself.
    let namespace = store.namespace("alpha");
    namespace.go_on_without_log(found.found_ms).await.unwrap();
    let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
    assert_eq!(rows, ["in the database"]);
    assert_eq!(holding(root.path(), "only in the log"), NOTHING);
    let health = store.health().files.remove(0);
    assert!(health.deleted_log && !health.without_log, "{health:?}");
    assert!(health.foreign_logs.is_empty(), "{health:?}");
}

/// The log of the database that is gone is deleted, and only then the store finds that the one
/// in its place is damaged, and asks about that. Whoever looks at that question is told of the
/// deleted log as well, and not only after the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_log_is_told_with_the_next_question() {
    let copies = Copies::Never;
    for wrong in ["a bad page", "no bytes"] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let mut theirs = a_backup(copies).await;
        killed(root.path(), copies).await;
        if wrong == "no bytes" {
            theirs.clear();
        }
        put(None, &theirs, &main);
        if wrong == "a bad page" {
            damage_file(&main).unwrap();
        }
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog, "{wrong}");
        assert!(!store.health().files[0].deleted_log, "{wrong}: too early");
        let namespace = store.namespace("alpha");
        let gone_on = namespace.go_on_without_log(found.found_ms).await;
        let Err(NotDone::StillBroken(next)) = gone_on else {
            panic!("{wrong}: {gone_on:?}");
        };
        assert_eq!(next.problem, Problem::Damaged, "{wrong}");
        assert_eq!(holding(root.path(), SECRET), NOTHING, "{wrong}");
        assert!(store.health().files[0].deleted_log, "{wrong}: untold");
        // It is still told when the question is answered: for the database that is there then.
        choose(&store, "alpha", Request::StartEmpty).await;
        assert!(store.health().files[0].deleted_log, "{wrong}: forgotten");
    }
}

/// While the store takes a foreign log away, somebody puts things right: the own log of the
/// database comes back, or the database whose log that is. Nobody has judged the two that are
/// there now, so nothing is set aside or deleted. They are looked at from the beginning and fit.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_fits_by_now_is_not_taken_away() {
    for (copies, when, back) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| [Fault::LogBeforeParting, Fault::LogAtParting].map(|it| (copies, it)))
        .flat_map(|(copies, when)| ["log", "database"].map(|back| (copies, when, back)))
    {
        let case = format!("{copies:?}, {when:?}, {back}");
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let log = log_of(&main);
        killed_with(root.path(), copies, "only in the log").await;
        let other = |path: &Path| PathBuf::from(format!("{}.other", path.display()));
        if back == "log" {
            // Another database with a log of its own, and the log of this one is late.
            let theirs = tempfile::tempdir().unwrap();
            killed_with(theirs.path(), copies, "only in their log").await;
            let from = main_file(theirs.path());
            put(None, &std::fs::read(&from).unwrap(), &main);
            std::fs::copy(log_of(&from), other(&log)).unwrap();
        } else {
            std::fs::rename(&main, other(&main)).unwrap();
            put(None, &a_backup(copies).await, &main);
        }

        let faults = Faults::default();
        faults.once(when);
        let mut config = config(root.path()).with_faults(&faults);
        config.retry = Duration::from_millis(50);
        let store = Store::start(config, alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog, "{case}");
        let namespace = store.namespace("alpha");
        let _ = namespace.go_on_without_log(found.found_ms).await;
        let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
        let expected = ["only in the log", "only in their log"][usize::from(back == "log")];
        assert_eq!(rows, [expected], "{case}");
        assert_eq!(foreign_logs(&store), NOTHING, "{case}");
        let health = store.health().files.remove(0);
        assert!(!health.deleted_log && !health.without_log, "{case}");
    }
}

/// The process is killed while it takes a foreign log away, when that has its new name. If the
/// right log came before the store looked for the last time, that was never moved. If it came
/// after that, it is moved, and the next start gives its name back. No row is missing, and nobody
/// has to ask for it: the store never had this database open before.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_came_in_time_survives_a_kill() {
    for (copies, when) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| [Fault::LogBeforeParting, Fault::LogAtParting].map(|it| (copies, it)))
    {
        let case = format!("{copies:?}, {when:?}");
        let (root, theirs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        killed_with(root.path(), copies, "only in the log").await;
        killed_with(theirs.path(), copies, "only in their log").await;
        let (main, from) = (main_file(root.path()), main_file(theirs.path()));
        put(None, &std::fs::read(&from).unwrap(), &main);
        let late = PathBuf::from(format!("{}.other", log_of(&main).display()));
        std::fs::copy(log_of(&from), late).unwrap();

        let faults = Faults::default();
        faults.once(when);
        faults.once(Fault::PartingPanics);
        let mut once = config(root.path()).with_faults(&faults);
        // After a kill it does nothing more.
        once.retry = match when {
            Fault::LogAtParting => Duration::from_secs(600),
            _ => Duration::from_millis(50),
        };
        let store = Store::start(once, alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog, "{case}");
        let namespace = store.namespace("alpha");
        let _ = namespace.go_on_without_log(found.found_ms).await;
        let moved = !faults.is_armed(Fault::PartingPanics);
        assert_eq!(moved, when == Fault::LogAtParting, "{case}");
        if !moved {
            assert!(log_of(&main).exists(), "{case}: the right log is away");
        }
        store.shutdown(SOON).await;

        let store = start(root.path(), alpha(copies));
        let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
        assert_eq!(rows, ["only in their log"], "{case}");
        assert_eq!(foreign_logs(&store), NOTHING, "{case}");
        let health = store.health().files.remove(0);
        assert!(!health.deleted_log && !health.without_log, "{case}");
    }
}

/// The log of a database that is gone is deleted, and then the disk fails. The log is away all
/// the same, so the store says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_log_is_told_also_if_the_disk_fails_then() {
    let copies = Copies::Never;
    let root = tempfile::tempdir().unwrap();
    killed(root.path(), copies).await;
    put(None, &a_backup(copies).await, &main_file(root.path()));
    let faults = Faults::default();
    faults.once(Fault::DeletedLogNotSynced);
    let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::ForeignLog);
    let namespace = store.namespace("alpha");
    let _ = namespace.go_on_without_log(found.found_ms).await;
    ready(&store, "alpha").await;
    assert!(!faults.is_armed(Fault::DeletedLogNotSynced));
    assert_eq!(holding(root.path(), SECRET), NOTHING);
    assert!(store.health().files[0].deleted_log, "untold");
}

/// A log was set aside earlier, and lies beside a database that is damaged today. Who chooses
/// to delete that one deletes the log with it, and who keeps the one keeps the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_set_aside_earlier_goes_when_somebody_deletes_the_database() {
    let copies = Copies::AskEachTime;
    for request in [Request::DeleteAndStartEmpty, Request::StartEmpty] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        with_secret(root.path(), copies).await;
        damage_file(&main).unwrap();
        let aside = set_aside_before(&main, Duration::from_secs(60), "a log");
        let store = start(root.path(), alpha(copies));
        choose(&store, "alpha", request).await;
        let kept = request == Request::StartEmpty;
        assert_eq!(aside.exists(), kept, "{request:?}");
        assert_eq!(foreign_logs(&store).len(), usize::from(kept), "{request:?}");
    }
}

/// A log that was set aside stays for seven days. Then the store deletes it, at a start or
/// while it runs or waits for an answer. Nothing else that has such a name goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_was_set_aside_goes_after_seven_days() {
    const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    let copies = Copies::Snapshots;
    for sound in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        with_secret(root.path(), copies).await;
        if !sound {
            damage_file(&main).unwrap();
        }
        let named = |name: &str| PathBuf::from(format!("{}.foreign-{name}", main.display()));
        let beta = root.path().join("she3list.beta.db");
        let old = set_aside_before(&main, WEEK, "a log");
        let soon = set_aside_before(&main, WEEK - Duration::from_secs(3), "a log");
        let young = set_aside_before(&main, WEEK - Duration::from_secs(3600), "a log");
        let index = named("1700000000000-shm");
        let others = [
            set_aside_before(&beta, WEEK * 2, "a log"),
            named("x-wal"),
            named("1700000000000-wal.txt"),
            named("-wal"),
        ];
        for path in std::iter::once(&index).chain(&others[1..]) {
            std::fs::write(path, "a log").unwrap();
        }
        let store = start(root.path(), alpha(copies));
        if sound {
            ready(&store, "alpha").await;
        } else {
            broken(&store, "alpha").await;
        }
        assert!(!old.exists() && !index.exists(), "{sound}");
        assert!(soon.exists() && young.exists(), "{sound}");
        until(&format!("{sound}: its time is over"), || !soon.exists()).await;
        let left = store.health().files.remove(0).foreign_logs;
        assert_eq!(left.len(), 1, "{sound}: {left:?}");
        assert_eq!(left[0].path, young, "{sound}");
        // The store says until when, and that is an hour from now.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let hour = left[0].until_ms - i64::try_from(now.as_millis()).unwrap();
        assert!((3_500_000..=3_600_000).contains(&hour), "{sound}: {hour}");
        assert!(young.exists(), "{sound}");
        assert!(others.iter().all(|path| path.exists()), "{sound}");
    }
}

/// A store starts while the clock is still behind: a log seems to have been set aside tomorrow.
/// It keeps its name, and so its seven days. Of another one the last change is younger than the
/// time in its name, so the clock was behind when that was set aside. It is not ten days old,
/// and its seven days begin now.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_is_not_deleted_because_the_clock_was_behind() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path());
    with_secret(root.path(), Copies::Snapshots).await;
    let now = std::time::SystemTime::now();
    let (ahead, behind) = (
        set_aside_at(&main, now + DAY),
        set_aside_at(&main, now - DAY * 10),
    );
    std::fs::write(&ahead, "tomorrow").unwrap();
    std::fs::write(&behind, "ten days ago").unwrap();
    let store = start(root.path(), alpha(Copies::Snapshots));
    ready(&store, "alpha").await;
    assert_eq!(std::fs::read_to_string(&ahead).unwrap(), "tomorrow");
    assert!(!behind.exists());
    let logs = store.health().files.remove(0).foreign_logs;
    let told = logs.iter().find(|log| log.path != ahead).unwrap();
    assert_eq!(std::fs::read_to_string(&told.path).unwrap(), "ten days ago");
    let now = now.duration_since(std::time::UNIX_EPOCH).unwrap() + DAY * 7;
    let late = told.until_ms - i64::try_from(now.as_millis()).unwrap();
    assert!((0..60_000).contains(&late), "{late}");
}

/// The clock is corrected a moment after a log was set aside. The process may end at any time,
/// and the next one does not know that the time in the name is a day too old. So the log gets the
/// right one within moments, and not at the next look an hour later: while the database is open,
/// and while there is a question about it.
#[tokio::test(flavor = "multi_thread")]
async fn a_corrected_clock_is_noticed_at_once() {
    const DAY_MS: i64 = 24 * 60 * 60 * 1000;
    for open in [true, false] {
        let copies = Copies::Snapshots;
        let (root, theirs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let log = log_of(&main_file(root.path()));
        let faults = Faults::default();
        with_secret(root.path(), copies).await;
        killed_with(theirs.path(), copies, "only in their log").await;
        let theirs = main_file(theirs.path());
        std::fs::rename(log_of(&theirs), &log).unwrap();
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog);
        if !open {
            // The next look does not get past the check, and asks about that.
            faults.always(Fault::CheckPanics);
        }
        let namespace = store.namespace("alpha");
        let _ = namespace.go_on_without_log(found.found_ms).await;
        until("the log is set aside", || foreign_logs(&store).len() == 1).await;
        looked_at(&store).await;
        let until_ms = || store.health().files.remove(0).foreign_logs[0].until_ms;
        let before = until_ms();
        faults.once(Fault::ClockCorrected);
        until("it has the right time", || until_ms() >= before + DAY_MS).await;
        assert!(until_ms() < before + DAY_MS + 1000, "not twice");
        assert_eq!(store.namespace("alpha").ready().is_ok(), open);
    }
}

/// The process was killed while a log had the name of one that nobody has looked at, and now yet
/// another log lies in its place. The first is set aside, with a row that is nowhere else. The
/// other one is judged like any log: it is not the one of this database, so somebody is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_cannot_have_its_name_back_is_kept() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let (root, theirs) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        killed_with(root.path(), copies, "only in the log").await;
        killed_with(theirs.path(), copies, "only in their log").await;
        let main = main_file(root.path());
        let log = log_of(&main);
        let own = std::fs::read(&log).unwrap();
        std::fs::rename(&log, format!("{}.parting-wal", main.display())).unwrap();
        std::fs::rename(log_of(&main_file(theirs.path())), &log).unwrap();
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::ForeignLog, "{copies:?}");
        let kept = foreign_logs(&store);
        assert_eq!(kept.len(), 1, "{copies:?}: {kept:?}");
        assert!(std::fs::read(&kept[0]).unwrap() == own, "{copies:?}");
        assert!(log.exists(), "{copies:?}: nobody has answered");
        assert!(!store.health().files[0].deleted_log, "{copies:?}");
    }
}

/// A database was made and is damaged before its first opening has ended, so nobody has written
/// down which engine it is from. The store cannot know whether another version could read it. It
/// asks under every kind, says that the version is unknown, and leaves the file as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_database_of_which_no_engine_is_known_is_asked_about() {
    for copies in [Copies::Snapshots].into_iter().chain(NO_SNAPSHOTS) {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        std::fs::write(&main, "not a database".repeat(1000)).unwrap();
        let before = std::fs::read(&main).unwrap();
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::OtherEngine, "{copies:?}");
        let told = "cannot read the database that Turso of unknown version wrote";
        assert!(found.detail.contains(told), "{copies:?}: {}", found.detail);
        assert_eq!(found.snapshot_ms, None, "{copies:?}");
        assert_eq!(store.health().last_recovery, None, "{copies:?}");
        assert!(std::fs::read(&main).unwrap() == before, "{copies:?}");
    }
}

/// Whoever wants to go on without the log, and gets the database with it because it is back,
/// has lost nothing, and the store does not say so. That holds to the last moment before the
/// database is opened.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_is_back_in_time_is_no_loss() {
    for when in ["never", "before the answer", "after the look"] {
        let copies = Copies::Never;
        let root = tempfile::tempdir().unwrap();
        killed(root.path(), copies).await;
        let log = log_of(&main_file(root.path()));
        let away = PathBuf::from(format!("{}.other", log.display()));
        std::fs::rename(&log, &away).unwrap();
        let faults = Faults::default();
        let mut slow = config(root.path()).with_faults(&faults);
        slow.retry = Duration::from_secs(1);
        let store = Store::start(slow, alpha(copies));
        let found = broken(&store, "alpha").await;
        match when {
            "before the answer" => std::fs::rename(&away, &log).unwrap(),
            "after the look" => faults.once(Fault::LogBeforeOpening),
            _ => {}
        }
        let done = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
        assert_eq!(done, Ok(()), "{when}");
        let handle = ready(&store, "alpha").await;
        let lost = when == "never";
        let there: &[&str] = if lost { &[] } else { &[SECRET] };
        assert_eq!(bodies(&handle, "alpha").await, there, "{when}");
        assert_eq!(store.health().files[0].without_log, lost, "{when}");
        // It stays true for as long as it is that database.
        store.request_check("a look").unwrap();
        until("it is looked at", || !store.health().open).await;
        ready(&store, "alpha").await;
        assert_eq!(store.health().files[0].without_log, lost, "{when}");
    }
}

/// Whoever copies an older log of the same database back writes into the file that is there,
/// so only what is in it says that it is not the last one. Its pages are older than those of
/// the database or of the log that it has taken the place of. It is not read, whether the
/// store ended in order or was killed, and nothing happens to the database.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_log_that_is_copied_back_is_not_read() {
    side_by_side(
        [Copies::Snapshots]
            .into_iter()
            .chain(NO_SNAPSHOTS)
            .flat_map(|copies| {
                [
                    "in order",
                    "killed",
                    "killed after another start",
                    "killed after the log was emptied",
                    "killed before anything was written",
                ]
                .map(|ending| (copies, ending))
            })
            .map(|(copies, ending)| one_an_old_log_that_is_copied_back_is_not_read(copies, ending)),
    )
    .await;
}

async fn one_an_old_log_that_is_copied_back_is_not_read(copies: Copies, ending: &'static str) {
    let case = format!("{copies:?}, {ending}");
    let root = tempfile::tempdir().unwrap();
    let main = main_file(root.path());
    let log = log_of(&main);
    let store = start(root.path(), alpha(copies));
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "first").await.unwrap();
    let old = std::fs::read(&log).unwrap();
    let more = async |handle: &store::Ready| {
        for row in 0..50 {
            let text = format!("row {row} {}", "x".repeat(200));
            add(handle, "alpha", &text).await.unwrap();
        }
    };
    let (rows, lost) = match ending {
        "in order" => {
            more(&handle).await;
            assert!(store.shutdown(SOON).await);
            (51, 0)
        }
        "killed" => {
            more(&handle).await;
            end_as_if_killed(store, &main).await;
            (51, 50)
        }
        "killed after another start" => {
            assert!(store.shutdown(SOON).await);
            let store = start(root.path(), alpha(copies));
            more(&ready(&store, "alpha").await).await;
            end_as_if_killed(store, &main).await;
            (51, 50)
        }
        "killed after the log was emptied" => {
            let large = "x".repeat(700_000);
            for row in 0..8 {
                let text = format!("large {row} {large}");
                add(&handle, "alpha", &text).await.unwrap();
            }
            until("the log is emptied", || {
                std::fs::metadata(&log).unwrap().len() < 4 << 20
            })
            .await;
            more(&handle).await;
            end_as_if_killed(store, &main).await;
            (59, 50)
        }
        _ => {
            more(&handle).await;
            assert!(store.shutdown(SOON).await);
            let store = start(root.path(), alpha(copies));
            ready(&store, "alpha").await;
            end_as_if_killed_idle(store, &main).await;
            (51, 0)
        }
    };
    let before = std::fs::read(&main).unwrap();
    std::fs::write(&log, &old).unwrap();

    let store = start(root.path(), alpha(copies));
    looked_at(&store).await;
    let found = store.namespace("alpha").broken();
    let found =
        found.unwrap_or_else(|| panic!("{case}: it was read; {:?}", store.health().last_recovery));
    assert!(found.detail.contains("log beside"), "{case}: {found:?}");
    assert!(std::fs::read(&main).unwrap() == before, "{case}");
    assert!(std::fs::read(&log).unwrap() == old, "{case}");
    // The person takes it away again.
    std::fs::remove_file(&log).unwrap();
    if lost > 0 {
        until("the right one is missed", || {
            let open = store.namespace("alpha").broken();
            open.is_some_and(|open| open.problem == Problem::MissingLog)
        })
        .await;
        choose(&store, "alpha", Request::TryAgain).await;
    }
    let handle = ready(&store, "alpha").await;
    let found = bodies(&handle, "alpha").await.len();
    // What was only in the log that is gone may be more than the last rows.
    assert!(
        found <= rows - lost && found + lost + 9 >= rows,
        "{case}: {found}"
    );
    assert_eq!(store.health().files[0].without_log, lost > 0, "{case}");
    assert_eq!(store.health().last_recovery, None, "{case}");
}

/// The log that was there at a kill is cut, or a shorter one is copied over it. It is the same
/// file, and somebody is asked, wherever it was cut. If nothing is left in it, it is missing. If
/// only its end is, it is not the one that the store has written.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_that_was_cut_is_missed() {
    for (copies, cut) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| ["all", "a frame", "a part of one", "a byte"].map(|cut| (copies, cut)))
    {
        let case = format!("{copies:?}, {cut}");
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let store = start(root.path(), alpha(copies));
        let handle = ready(&store, "alpha").await;
        for row in ["first", "second"] {
            add(&handle, "alpha", row).await.unwrap();
        }
        end_as_if_killed(store, &main).await;
        let log = std::fs::File::options()
            .write(true)
            .open(log_of(&main))
            .unwrap();
        let length = log.metadata().unwrap().len();
        let less = match cut {
            "all" => length,
            "a frame" => 24 + 4096,
            "a part of one" => 100,
            _ => 1,
        };
        log.set_len(length - less).unwrap();

        let store = start(root.path(), alpha(copies));
        looked_at(&store).await;
        let found = store.namespace("alpha").broken();
        let mut found = found.unwrap_or_else(|| panic!("{case}: nobody hears of it"));
        let namespace = store.namespace("alpha");
        if cut != "all" {
            assert_eq!(found.problem, Problem::ForeignLog, "{case}");
            let gone_on = namespace.go_on_without_log(found.found_ms).await;
            let Err(NotDone::StillBroken(next)) = gone_on else {
                panic!("{case}: {gone_on:?}, and the right one is missing");
            };
            found = next;
        }
        assert_eq!(found.problem, Problem::MissingLog, "{case}");
        choose(&store, "alpha", Request::TryAgain).await;
        let health = store.health().files.remove(0);
        assert!(health.without_log, "{case}");
        assert_eq!(
            health.foreign_logs.len(),
            usize::from(cut != "all"),
            "{case}"
        );
    }
}

/// The engine begins the log and writes the pages of a change into it before the change is
/// stored. If the process is killed then, there is something in the log and no change. The next
/// one has nothing to empty and leaves that there, and may be killed as well. Nobody is asked about
/// it, and nothing is missing.
#[tokio::test(flavor = "multi_thread")]
async fn a_log_without_a_finished_change_is_an_empty_one() {
    for (copies, pages) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| [(copies, false), (copies, true)])
    {
        let case = format!("{copies:?}, pages {pages}");
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let store = start(root.path(), alpha(copies));
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "before").await.unwrap();
        let mut log = std::fs::read(log_of(&main)).unwrap();
        assert!(store.shutdown(SOON).await);

        let store = start(root.path(), alpha(copies));
        ready(&store, "alpha").await;
        // As it is while the first change is being stored: the beginning, and perhaps a page that
        // is not the last of the change.
        let frame = 24 + u32::from_be_bytes(log[8..12].try_into().unwrap()) as usize;
        assert_eq!(log[32 + 4..32 + 8], [0; 4], "{case}");
        log.truncate(if pages { 32 + frame } else { 32 });
        end_as_if_killed_idle(store, &main).await;
        std::fs::write(log_of(&main), &log).unwrap();
        let note = std::fs::read_to_string(main.with_extension("written")).unwrap();
        assert!(note.starts_with("log=emptied"), "{case}: {note}");

        for kill in 0..3 {
            let store = start(root.path(), alpha(copies));
            looked_at(&store).await;
            assert_eq!(store.namespace("alpha").broken(), None, "{case}, {kill}");
            let handle = ready(&store, "alpha").await;
            assert_eq!(bodies(&handle, "alpha").await, ["before"], "{case}, {kill}");
            assert!(!store.health().files[0].without_log, "{case}, {kill}");
            if kill == 2 {
                add(&handle, "alpha", "after").await.unwrap();
            }
            end_as_if_killed_idle(store, &main).await;
        }

        // If there should be a change in it, that is missing, and the log is no other one.
        let log = std::fs::read(log_of(&main)).unwrap();
        std::fs::write(log_of(&main), &log[..32]).unwrap();
        let store = start(root.path(), alpha(copies));
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::MissingLog, "{case}");
        let handle = choose(&store, "alpha", Request::TryAgain).await;
        assert_eq!(bodies(&handle, "alpha").await, ["before"], "{case}");
        assert!(store.health().files[0].without_log, "{case}");
    }
}

/// Another process for the next test. It writes rows until it is killed, and says of each in
/// a file that it is stored.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "only as another process of the two tests below"]
async fn writes_until_it_is_killed() {
    use std::io::Write as _;
    let Some(root) = std::env::var_os("SHE3LIST_KILLED").map(PathBuf::from) else {
        return;
    };
    let length = std::env::var("SHE3LIST_KILLED_LENGTH").ok();
    let length = length.map_or(900, |length| length.parse::<usize>().unwrap());
    let store = start(&root, alpha(Copies::Never));
    let handle = ready(&store, "alpha").await;
    let count = handle.query(sql!("SELECT count(*) FROM alpha__notes"));
    let mut row = count.await.unwrap()[0].integer(0).unwrap() as usize;
    let mut stored = std::fs::File::create(root.join("stored")).unwrap();
    loop {
        let text = format!("row {row} {}", "x".repeat(row % 7 * length));
        add(&handle, "alpha", &text).await.unwrap();
        writeln!(stored, "{row}").unwrap();
        row += 1;
    }
}

/// A real kill, at any moment. The own log is always known again, so nobody is asked anything
/// and every row is there that was stored. An older copy of it, of this process or of an
/// earlier one, never is.
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_process_leaves_a_log_that_is_known() {
    let root = tempfile::tempdir().unwrap();
    let (main, stored) = (main_file(root.path()), root.path().join("stored"));
    let log = log_of(&main);
    let lines = || {
        let text = std::fs::read_to_string(&stored).unwrap_or_default();
        text.lines()
            .last()
            .map_or(0, |row| row.parse::<usize>().unwrap() + 1)
    };
    let run_until_killed = async |rows: usize, copied_after: usize| {
        let _ = std::fs::remove_file(&stored);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "writes_until_it_is_killed", "--ignored"])
            .env("SHE3LIST_KILLED", root.path())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let written = || {
            let text = std::fs::read_to_string(&stored).unwrap_or_default();
            text.lines().count()
        };
        until("it has written", || written() >= copied_after).await;
        let old = std::fs::read(&log).unwrap();
        until("it has written more", || written() >= rows).await;
        child.kill().unwrap();
        child.wait().unwrap();
        old
    };
    let mut older = Vec::new();
    for round in 0..12 {
        let old = run_until_killed(4 + round * 3, 1 + round).await;
        let acknowledged = lines();
        if round % 3 == 2 {
            let right = std::fs::read(&log).unwrap();
            for (which, wrong) in [("this process", &old), ("an earlier one", &older)] {
                std::fs::write(&log, wrong).unwrap();
                let store = start(root.path(), alpha(Copies::Never));
                looked_at(&store).await;
                let found = store.namespace("alpha").broken();
                assert!(found.is_some(), "{round}: a log of {which} was read");
                assert!(store.shutdown(SOON).await);
            }
            std::fs::write(&log, right).unwrap();
        }
        let store = start(root.path(), alpha(Copies::Never));
        looked_at(&store).await;
        assert_eq!(store.namespace("alpha").broken(), None, "{round}");
        let handle = ready(&store, "alpha").await;
        let rows = bodies(&handle, "alpha").await;
        assert!(
            rows.len() >= acknowledged,
            "{round}: {} {acknowledged}",
            rows.len()
        );
        for (number, row) in rows.iter().enumerate() {
            assert!(row.starts_with(&format!("row {number} ")), "{round}: {row}");
        }
        assert!(!store.health().files[0].without_log, "{round}");
        assert!(store.shutdown(SOON).await);
        older = old;
    }
}

/// The other process is really killed while it empties its log, and in the first change after
/// that, when the store knows least about it. Its note says when that is. By the time a signal
/// arrives the moment may be over, so the process is stopped first, and goes on if it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_killed_while_its_log_begins_again_loses_nothing() {
    use rustix::process::{Pid, Signal, kill_process};
    let root = tempfile::tempdir().unwrap();
    let (main, stored) = (main_file(root.path()), root.path().join("stored"));
    let note = main.with_extension("written");
    let log = log_of(&main);
    let says = |moment: &str| {
        let text = std::fs::read(&note).unwrap_or_default();
        // While it is being emptied there is still something in it.
        let full = || std::fs::metadata(&log).is_ok_and(|log| log.len() > 1 << 20);
        text.starts_with(moment.as_bytes()) && (moment == "log=begun" || full())
    };
    for (round, moment) in ["log=emptied", "log=begun"]
        .into_iter()
        .cycle()
        .take(12)
        .enumerate()
    {
        let case = format!("{round}, {moment}");
        let _ = std::fs::remove_file(&stored);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "writes_until_it_is_killed", "--ignored"])
            .env("SHE3LIST_KILLED", root.path())
            .env("SHE3LIST_KILLED_LENGTH", "60000")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let acknowledged = || {
            let text = std::fs::read_to_string(&stored).unwrap_or_default();
            text.lines()
                .last()
                .map_or(0, |row| row.parse().unwrap_or(0))
        };
        // Not at its start, where nothing was written yet.
        until("it has written", || acknowledged() > 0).await;
        let signal = |signal| {
            kill_process(Pid::from_raw(child.id().cast_signed()).unwrap(), signal).unwrap();
        };
        let stopped = || {
            let state = std::fs::read_to_string(format!("/proc/{}/stat", child.id()));
            let state = state.unwrap();
            state.rsplit(')').next().unwrap().starts_with(" T")
        };
        let since = std::time::Instant::now();
        loop {
            assert!(since.elapsed() < SOON * 2, "{case}: it never came");
            if !says(moment) {
                std::thread::yield_now();
                continue;
            }
            signal(Signal::STOP);
            while !stopped() {
                std::thread::yield_now();
            }
            if says(moment) {
                break;
            }
            signal(Signal::CONT);
        }
        child.kill().unwrap();
        child.wait().unwrap();

        let last = acknowledged();
        let store = start(root.path(), alpha(Copies::Never));
        looked_at(&store).await;
        assert_eq!(store.namespace("alpha").broken(), None, "{case}");
        let rows = bodies(&ready(&store, "alpha").await, "alpha").await;
        assert!(rows.len() > last, "{case}: {} of {last}", rows.len());
        for (number, row) in rows.iter().enumerate() {
            assert!(row.starts_with(&format!("row {number} ")), "{case}");
        }
        let health = store.health();
        assert!(!health.files[0].without_log, "{case}");
        assert_eq!(health.set_aside, NOTHING, "{case}");
        assert_eq!(health.last_recovery, None, "{case}");
        assert!(store.shutdown(SOON).await);
    }
}

/// What nobody can open says which file it is, whatever stands in the way.
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_opened_is_named() {
    use std::os::unix::fs::PermissionsExt as _;
    for (wrong, side) in [
        ("a link", "-wal"),
        ("a link", "-shm"),
        ("a link", ""),
        ("a socket", ""),
        ("a directory", ""),
        ("no rights", ""),
    ] {
        let case = format!("{wrong} at the database{side}");
        let root = tempfile::tempdir().unwrap();
        with_secret(root.path(), Copies::Snapshots).await;
        let main = main_file(root.path());
        let place = PathBuf::from(format!("{}{side}", main.display()));
        let away = root.path().join("away");
        if place.exists() {
            std::fs::rename(&place, &away).unwrap();
        } else {
            std::fs::write(&away, "").unwrap();
        }
        let mut open = None;
        match wrong {
            "a link" => std::os::unix::fs::symlink(&away, &place).unwrap(),
            "a socket" => open = Some(std::os::unix::net::UnixListener::bind(&place).unwrap()),
            "a directory" => std::fs::create_dir(&place).unwrap(),
            _ => {
                std::fs::copy(&away, &place).unwrap();
                let none = std::fs::Permissions::from_mode(0o000);
                std::fs::set_permissions(&place, none).unwrap();
            }
        }
        let store = start(root.path(), alpha(Copies::Snapshots));
        let namespace = store.namespace("alpha");
        until(&format!("{case}: it is not available"), || {
            let error = namespace.ready().err();
            error.is_some_and(|error| error.why == store::Why::Waiting(store::Waiting::Unavailable))
        })
        .await;
        let error = namespace.ready().err().unwrap();
        let named = place.display().to_string();
        assert!(error.detail.contains(&named), "{case}: {error}");
        assert_eq!(namespace.broken(), None, "{case}");
        drop(open);
        if wrong == "a directory" {
            std::fs::remove_dir(&place).unwrap();
        } else {
            std::fs::remove_file(&place).unwrap();
        }
        if side.is_empty() {
            std::fs::rename(&away, &place).unwrap();
        }
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await.len(), 300, "{case}");
    }
}

/// Somebody puts yet another log there as soon as the store has set the first one aside. Nobody
/// has looked at the database without that one, so nothing is replaced: the store begins again,
/// and sets that one aside as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_foreign_log_is_set_aside_as_well() {
    for (copies, when) in [Copies::Snapshots]
        .into_iter()
        .chain(NO_SNAPSHOTS)
        .flat_map(|copies| {
            [Fault::LogAfterParting, Fault::LogWhileParting].map(|when| (copies, when))
        })
    {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let log = log_of(&main);
        let [first, second] =
            ["first", "other"].map(|name| PathBuf::from(format!("{}.{name}", log.display())));
        // Two logs without which the store has gone on.
        for away in [&first, &second] {
            killed_with(root.path(), copies, &format!("in {}", away.display())).await;
            std::fs::rename(&log, away).unwrap();
            let store = start(root.path(), alpha(copies));
            choose(&store, "alpha", Request::TryAgain).await;
            assert!(store.shutdown(SOON).await);
        }
        let before = std::fs::read(&main).unwrap();
        std::fs::rename(&first, &log).unwrap();

        let faults = Faults::default();
        faults.once(when);
        let store = Store::start(config(root.path()).with_faults(&faults), alpha(copies));
        let found = broken(&store, "alpha").await;
        let _ = answer(&store, "alpha", found.found_ms, answers(copies)[0]).await;
        looked_at(&store).await;
        assert!(!second.exists(), "{copies:?}, {when:?}: it was put there");
        assert_eq!(store.health().last_recovery, None, "{copies:?}, {when:?}");
        assert!(
            std::fs::read(&main).unwrap() == before,
            "{copies:?}, {when:?}"
        );
        ready(&store, "alpha").await;
        // The first is what he was asked about. Nobody has answered for the second.
        let kept = foreign_logs(&store);
        let keeps = if copies == Copies::Never { 1 } else { 2 };
        assert_eq!(kept.len(), keeps, "{copies:?}, {when:?}: {kept:?}");
    }
}
