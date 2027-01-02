//! A database that cannot be opened waits for a person's choice. Nothing is
//! replaced before that, and nothing is ever deleted.
mod common;
use common::*;
use std::{
    collections::BTreeMap,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Files, NotDone, Overflow, Problem, Request, State, Store, Waiting, Why,
    testing::{Fault, Faults, damage_file},
};

fn alpha() -> Vec<store::Registration> {
    vec![notes("alpha", Overflow::Refuse)]
}

fn main_file(root: &Path) -> PathBuf {
    common::main_file(root, "alpha")
}

/// What is wrong with the database, and what the health calls it.
const WRONG: [(&str, Problem); 5] = [
    ("missing", Problem::Missing),
    ("no bytes", Problem::Damaged),
    ("no database", Problem::Damaged),
    ("a bad page", Problem::Damaged),
    ("only the log", Problem::Missing),
];

/// What there is to go back to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Copies {
    One,
    Damaged,
    None,
}

/// Leave a database with "old" in the snapshot, "new" beside it, and damage.
async fn break_it(root: &Path, wrong: &str, copies: Copies) {
    let store = start(root, alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "old").await.unwrap();
    if copies != Copies::None {
        store.snapshot().await.result.unwrap();
    }
    let filler: Vec<_> = (0..200)
        .map(|index| {
            let text = format!("new {index} {}", "x".repeat(300));
            store::sql!("INSERT INTO alpha__notes(body) VALUES (?1)", text)
        })
        .collect();
    handle.write(filler).await.unwrap();
    assert!(store.shutdown(SOON).await);
    if copies == Copies::Damaged {
        damage_file(&snapshots(root, "alpha")[0]).unwrap();
    }
    let main = main_file(root);
    fold(&main);
    let log = PathBuf::from(format!("{}-wal", main.display()));
    let without_log = || match std::fs::remove_file(&log) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => panic!("{error}"),
        _ => {}
    };
    match wrong {
        "missing" => {
            for suffix in ["", "-wal", "-tshm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", main.display()));
            }
        }
        "no bytes" => {
            without_log();
            std::fs::write(&main, "").unwrap();
        }
        "no database" => {
            without_log();
            std::fs::write(&main, "something else".repeat(1000)).unwrap();
        }
        "a bad page" => damage_file(&main).unwrap(),
        "only the log" => {
            std::fs::write(&log, "what a log may hold").unwrap();
            std::fs::remove_file(&main).unwrap();
        }
        other => panic!("{other}"),
    }
}

/// Every file with its contents, but those that only say who runs or waits.
fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for directory in [root.to_owned(), root.join("snapshots")] {
        for entry in std::fs::read_dir(directory).into_iter().flatten() {
            let path = entry.unwrap().path();
            let end = path.extension().unwrap_or_default().to_owned();
            if path.is_file() && end != "lock" && end != "recover" && end != "db-tshm" {
                all.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    all
}

/// How many databases were set aside, without counting their side files.
fn databases(set_aside: &[PathBuf]) -> usize {
    let side = |path: &PathBuf| {
        let name = path.to_string_lossy();
        name.ends_with("-wal") || name.ends_with("-tshm")
    };
    set_aside.iter().filter(|path| !side(path)).count()
}

/// The health says what is wrong and what can be done, the service gets a clear
/// error at once, and the files stay as they are: for as long as nobody
/// chooses, at the next start, and if somebody only asks to try again.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_happens_until_somebody_chooses() {
    for (wrong, problem) in WRONG {
        for copies in [Copies::One, Copies::Damaged, Copies::None] {
            let case = format!("{wrong}, {copies:?}");
            let root = tempfile::tempdir().unwrap();
            break_it(root.path(), wrong, copies).await;
            let mut before = contents(root.path());
            let store = start(root.path(), alpha());
            let found = broken(&store, "alpha").await;
            assert_eq!(found.problem, problem, "{case}");
            assert_eq!(found.snapshot_ms.is_some(), copies == Copies::One, "{case}");
            let bad = usize::from(copies == Copies::Damaged);
            assert_eq!(found.bad_snapshots, bad, "{case}");
            assert_eq!(found.last_write_ms.is_some(), wrong != "missing", "{case}");
            for request in [Request::StartEmpty, Request::TryAgain] {
                assert!(found.offers(request));
            }
            assert_eq!(
                found.offers(Request::RestoreSnapshot),
                copies == Copies::One
            );
            let health = store.health();
            assert_eq!(health.files[0].broken.as_ref(), Some(&found), "{case}");
            assert!(health.detail.contains(&found.detail) && !health.open);
            assert!(health.last_recovery.is_none() && health.set_aside.is_empty());

            // The service goes on without its data, and hears why at once.
            let namespace = store.namespace("alpha");
            let error = namespace.ready_within(Duration::ZERO).await.err().unwrap();
            assert_eq!(error.why, Why::Waiting(Waiting::Choice), "{case}");
            assert!(error.detail.contains("until somebody chooses"), "{error}");

            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(namespace.broken().as_ref(), Some(&found), "{case}");
            let again = namespace.recover(found.found_ms, Request::TryAgain).await;
            assert_eq!(again, Err(NotDone::StillBroken(found.clone())), "{case}");
            if copies != Copies::One {
                let restore = namespace.recover(found.found_ms, Request::RestoreSnapshot);
                assert_eq!(restore.await, Err(NotDone::NoSnapshot), "{case}");
            }
            assert!(store.shutdown(SOON).await);
            let store = start(root.path(), alpha());
            assert_eq!(broken(&store, "alpha").await.problem, problem, "{case}");
            assert!(store.shutdown(SOON).await);
            // One more: that a person is asked.
            let note = root.path().join(format!("{}.asked", stem("alpha")));
            before.insert(note.clone(), std::fs::read(&note).unwrap());
            assert!(before == contents(root.path()), "{case}: a file changed");
        }
    }
}

/// Both ways to replace a database do what they say, leave what was there under
/// another name, and are reported.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_chosen_is_done() {
    for (wrong, _) in WRONG {
        for (copies, request) in [
            (Copies::One, Request::RestoreSnapshot),
            (Copies::One, Request::StartEmpty),
            (Copies::Damaged, Request::StartEmpty),
            (Copies::None, Request::StartEmpty),
        ] {
            let case = format!("{wrong}, {copies:?}, {request:?}");
            let root = tempfile::tempdir().unwrap();
            break_it(root.path(), wrong, copies).await;
            let main = main_file(root.path());
            let damaged = std::fs::read(&main).ok();
            let store = start(root.path(), alpha());
            let found = broken(&store, "alpha").await;
            let handle = choose(&store, "alpha", request).await;
            let restored = request == Request::RestoreSnapshot;
            let expected: &[&str] = if restored { &["old"] } else { &[] };
            assert_eq!(bodies(&handle, "alpha").await, expected, "{case}");
            add(&handle, "alpha", "goes on").await.unwrap();
            assert_eq!(store.namespace("alpha").broken(), None);
            let health = store.health();
            assert!(health.open && health.files[0].broken.is_none());
            let record = health.last_recovery.expect("a report");
            assert_eq!(record.chosen, Some(request), "{case}");
            let from = found.snapshot_ms.filter(|_| restored);
            assert_eq!(record.restored_from_ms, from, "{case}");
            assert_eq!(record.last_write_ms, found.last_write_ms, "{case}");
            if let Some(damaged) = damaged {
                let kept = std::fs::read(&record.moved_aside[0]).unwrap();
                assert!(kept == damaged, "{case}");
            }
            for path in &record.moved_aside {
                assert!(health.set_aside.contains(path), "{case}");
            }
            // The snapshots are still there, whatever was chosen.
            let left = usize::from(copies != Copies::None);
            assert_eq!(snapshots(root.path(), "alpha").len(), left, "{case}");
            // Nothing is open any more.
            let namespace = store.namespace("alpha");
            let late = namespace.recover(found.found_ms, request).await;
            assert_eq!(late, Err(NotDone::NotBroken), "{case}");
            assert!(store.shutdown(SOON).await);
            let store = start(root.path(), alpha());
            let bodies = bodies(&ready(&store, "alpha").await, "alpha").await;
            assert_eq!(bodies.last().unwrap(), "goes on", "{case}");
        }
    }
}

/// Two dialogs, or two processes, may answer at the same time. One answer is
/// carried out. The others hear why theirs is not, and nothing is done twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_several_answers_one_counts() {
    for round in 0..10 {
        let root = tempfile::tempdir().unwrap();
        break_it(root.path(), "a bad page", Copies::One).await;
        let store = start(root.path(), alpha());
        let found = broken(&store, "alpha").await;
        let answers = [
            Request::RestoreSnapshot,
            Request::StartEmpty,
            Request::RestoreSnapshot,
            Request::StartEmpty,
        ]
        .map(|request| {
            let namespace = store.namespace("alpha");
            let about = found.found_ms;
            tokio::spawn(async move { (request, namespace.recover(about, request).await) })
        });
        let mut done = Vec::new();
        for answer in answers {
            match answer.await.unwrap() {
                (request, Ok(())) => done.push(request),
                (_, Err(NotDone::AlreadyAsked | NotDone::NotBroken)) => {}
                (_, other) => panic!("{round}: {other:?}"),
            }
        }
        assert_eq!(done.len(), 1, "{round}");
        let handle = ready(&store, "alpha").await;
        let expected: &[&str] = match done[0] {
            Request::RestoreSnapshot => &["old"],
            _ => &[],
        };
        assert_eq!(bodies(&handle, "alpha").await, expected);
        let health = store.health();
        assert_eq!(health.last_recovery.unwrap().chosen, Some(done[0]));
        assert_eq!(databases(&health.set_aside), 1, "{:?}", health.set_aside);
    }
}

/// Every process that shares the file asks the person. The first answer
/// replaces the file, and the other one finds it sound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_processes_replace_a_shared_file_once() {
    if files() == Files::PerNamespace {
        return; // `only_the_owner_is_asked`
    }
    for round in 0..10 {
        let root = tempfile::tempdir().unwrap();
        break_it(root.path(), "a bad page", Copies::One).await;
        let one = start(root.path(), alpha());
        let two = start(root.path(), vec![notes("beta", Overflow::Refuse)]);
        let first = broken(&one, "alpha").await;
        let second = broken(&two, "beta").await;
        let (alpha, beta) = (one.namespace("alpha"), two.namespace("beta"));
        let (done, also) = tokio::join!(
            alpha.recover(first.found_ms, Request::RestoreSnapshot),
            beta.recover(second.found_ms, Request::StartEmpty),
        );
        // Whoever comes second may see that before it can ask.
        for result in [done, also] {
            assert!(
                matches!(result, Ok(()) | Err(NotDone::NotBroken)),
                "{result:?}"
            );
        }
        let handle = ready(&one, "alpha").await;
        add(&ready(&two, "beta").await, "beta", "together")
            .await
            .unwrap();
        let health = one.health();
        let expected: &[&str] = match health.last_recovery.unwrap().chosen {
            Some(Request::RestoreSnapshot) => &["old"],
            _ => &[],
        };
        assert_eq!(bodies(&handle, "alpha").await, expected, "{round}");
        assert_eq!(databases(&health.set_aside), 1, "{:?}", health.set_aside);
    }
}

/// An answer to what is not the question any more does nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_answer_does_nothing() {
    let root = tempfile::tempdir().unwrap();
    break_it(root.path(), "no database", Copies::One).await;
    let main = main_file(root.path());
    let store = start(root.path(), alpha());
    let namespace = store.namespace("alpha");
    let first = broken(&store, "alpha").await;
    // Somebody puts another file there, which is no better.
    let other = root.path().join("other");
    std::fs::write(&other, "even less of a database".repeat(1000)).unwrap();
    std::fs::rename(&other, &main).unwrap();
    until("it is looked at", || {
        namespace.broken().is_some_and(|now| now != first)
    })
    .await;
    let old = namespace.recover(first.found_ms, Request::StartEmpty).await;
    assert_eq!(old, Err(NotDone::Outdated));
    let left = "even less of a database".repeat(1000);
    assert_eq!(std::fs::read(&main).unwrap(), left.as_bytes());
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["old"]);
    // A name that was never given to a question.
    let nothing = answer(&store, "alpha", 1, Request::StartEmpty).await;
    assert_eq!(nothing, Err(NotDone::NotBroken));
    let stranger = answer(&store, "nobody", 1, Request::StartEmpty).await;
    assert!(matches!(stranger, Err(NotDone::Unavailable(_))));
}

/// Whoever waits and brings the file back by himself does not have to tell
/// anybody. And a request that comes at the same moment replaces nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_comes_back_is_used() {
    for request in [None, Some(Request::StartEmpty), Some(Request::TryAgain)] {
        let root = tempfile::tempdir().unwrap();
        let main = main_file(root.path());
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        add(&handle, "alpha", "one").await.unwrap();
        end_as_if_killed(store, &main).await;
        let away = |suffix: &str| {
            let name = format!("{}{suffix}", main.display());
            (PathBuf::from(&name), PathBuf::from(format!("{name}.away")))
        };
        for (here, there) in ["", "-wal"].map(away) {
            if here.exists() {
                std::fs::rename(here, there).unwrap();
            }
        }
        let store = start(root.path(), alpha());
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Missing);
        for (here, there) in ["-wal", ""].map(away) {
            if there.exists() {
                std::fs::rename(there, here).unwrap();
            }
        }
        if let Some(request) = request {
            let done = answer(&store, "alpha", found.found_ms, request).await;
            assert!(matches!(done, Ok(()) | Err(NotDone::NotBroken)), "{done:?}");
        }
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, ["one"], "{request:?}");
        let health = store.health();
        assert!(health.last_recovery.is_none() && health.set_aside.is_empty());
    }
}

/// If a replacement cannot be finished, because the disk is full for example,
/// that is said, something else can be chosen, and it goes on by itself when the
/// reason is gone.
#[tokio::test(flavor = "multi_thread")]
async fn an_obstacle_is_reported_and_waited_for() {
    for switch in [false, true] {
        let root = tempfile::tempdir().unwrap();
        break_it(root.path(), "a bad page", Copies::One).await;
        let mut config = config(root.path());
        if switch {
            config.retry = Duration::from_secs(60); // so that the person is first
        }
        let store = Store::start(config, alpha());
        let found = broken(&store, "alpha").await;
        let obstacle = PathBuf::from(format!("{}.new", main_file(root.path()).display()));
        std::fs::create_dir(&obstacle).unwrap();
        let namespace = store.namespace("alpha");
        let restore = namespace.recover(found.found_ms, Request::RestoreSnapshot);
        let Err(NotDone::StillBroken(now)) = restore.await else {
            panic!("there is an obstacle");
        };
        assert!(now.detail.contains("could not be finished"), "{now:?}");
        assert!(now.offers(Request::RestoreSnapshot));
        std::fs::remove_dir(&obstacle).unwrap();
        let handle = if switch {
            choose(&store, "alpha", Request::StartEmpty).await
        } else {
            ready(&store, "alpha").await
        };
        let expected: &[&str] = if switch { &[] } else { &["old"] };
        assert_eq!(bodies(&handle, "alpha").await, expected);
        let record = store.health().last_recovery.unwrap();
        assert!(record.moved_aside[0].exists(), "{record:?}");
        assert_eq!(record.restored_from_ms.is_some(), !switch);
    }
}

/// The file cannot be judged, and nothing says that it is damaged. The person
/// may give it up, and what they chose is not undone by the next look.
#[tokio::test(flavor = "multi_thread")]
async fn an_unclear_file_can_be_given_up() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "old").await.unwrap();
    store.snapshot().await.result.unwrap();
    add(&handle, "alpha", "new").await.unwrap();
    assert!(store.shutdown(SOON).await);
    let faults = Faults::default();
    let panics = |times| (0..times).for_each(|_| faults.once(Fault::CheckPanics));
    panics(3);
    let mut config = config(root.path()).with_faults(&faults);
    config.retry = Duration::from_secs(60);
    let store = Store::start(config, alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::Unclear);
    assert!(found.detail.contains("the engine panicked"), "{found:?}");
    panics(3);
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["old"]);
    assert_eq!(databases(&store.health().set_aside), 1);
}

/// Whoever stops waiting for the answer does not stop the work.
#[tokio::test(flavor = "multi_thread")]
async fn an_impatient_caller_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    break_it(root.path(), "a bad page", Copies::One).await;
    let store = start(root.path(), alpha());
    let found = broken(&store, "alpha").await;
    let namespace = store.namespace("alpha");
    let mut changes = namespace.changes().unwrap();
    changes.mark_unchanged();
    let request = namespace.recover(found.found_ms, Request::RestoreSnapshot);
    let _ = tokio::time::timeout(Duration::ZERO, request).await;
    // `changes` is enough to see the end of it.
    while namespace.state() != Some(State::Ok) {
        let change = tokio::time::timeout(SOON, changes.changed()).await;
        change.expect("something changes").unwrap();
    }
    let handle = namespace.ready().unwrap();
    assert_eq!(bodies(&handle, "alpha").await, ["old"]);
}

/// What the tests of services use, many times over.
#[tokio::test(flavor = "multi_thread")]
async fn a_database_is_broken_on_demand() {
    for round in 0..10 {
        let test = test_store(alpha());
        let handle = ready(&test.store, "alpha").await;
        add(&handle, "alpha", "old").await.unwrap();
        test.store.snapshot().await.result.unwrap();
        add(&handle, "alpha", "new").await.unwrap();
        let found = test.break_database("alpha").await;
        assert_eq!(found.problem, Problem::Damaged, "{round}");
        let handle = choose(&test.store, "alpha", Request::RestoreSnapshot).await;
        assert_eq!(bodies(&handle, "alpha").await, ["old"], "{round}");
    }
}

/// Somebody writes something else into the same file, or the snapshot that was
/// offered goes away. Both make it another question.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_about_the_contents_it_was_asked_for() {
    for quick in [false, true] {
        let root = tempfile::tempdir().unwrap();
        break_it(root.path(), "no database", Copies::One).await;
        let main = main_file(root.path());
        let mut config = config(root.path());
        if quick {
            config.poll = Duration::from_secs(60); // The answer is there first.
        }
        let store = Store::start(config, alpha());
        let namespace = store.namespace("alpha");
        let first = broken(&store, "alpha").await;
        // In one step and of the same length. `fs::write` empties the file first, and a look at
        // that moment asks about an empty file, which is another question.
        let left = "something new!".repeat(1000);
        assert_eq!(std::fs::metadata(&main).unwrap().len(), left.len() as u64);
        let file = std::fs::File::options().write(true).open(&main).unwrap();
        file.write_all_at(left.as_bytes(), 0).unwrap();
        drop(file);
        if !quick {
            until("it is looked at", || {
                namespace.broken().is_some_and(|now| now != first)
            })
            .await;
        }
        let old = namespace.recover(first.found_ms, Request::StartEmpty).await;
        match old {
            Err(NotDone::Outdated) if !quick => {}
            Err(NotDone::StillBroken(now)) if quick => assert_ne!(now.found_ms, first.found_ms),
            other => panic!("{quick}: {other:?}"),
        }
        assert_eq!(std::fs::read(&main).unwrap(), left.as_bytes(), "{quick}");
        let second = broken(&store, "alpha").await;
        assert_ne!(second.found_ms, first.found_ms);

        // Another look at the same contents is the same question.
        let again = namespace.recover(second.found_ms, Request::TryAgain).await;
        assert_eq!(again, Err(NotDone::StillBroken(second.clone())));

        std::fs::remove_file(&snapshots(root.path(), "alpha")[0]).unwrap();
        let gone = namespace
            .recover(second.found_ms, Request::RestoreSnapshot)
            .await;
        assert_eq!(gone, Err(NotDone::NoSnapshot));
        let third = broken(&store, "alpha").await;
        assert!(third.found_ms != second.found_ms && third.snapshot_ms.is_none());
        let late = namespace
            .recover(second.found_ms, Request::StartEmpty)
            .await;
        assert_eq!(late, Err(NotDone::Outdated));

        // And if the file goes, it is another problem.
        std::fs::remove_file(&main).unwrap();
        let answer = namespace.recover(third.found_ms, Request::TryAgain).await;
        assert!(matches!(
            answer,
            Err(NotDone::StillBroken(_) | NotDone::Outdated)
        ));
        let fourth = broken(&store, "alpha").await;
        assert_eq!(fourth.problem, Problem::Missing);
        assert_ne!(fourth.found_ms, third.found_ms);
    }
}

/// The store's own looks at a damaged file leave no trace, also if there is
/// something in the log. Otherwise every look would make it another question.
#[tokio::test(flavor = "multi_thread")]
async fn looking_does_not_change_the_question() {
    let root = tempfile::tempdir().unwrap();
    for part in ["in the file", "in the log"] {
        // Opening the database empties the log of the last time into the file.
        let store = start(root.path(), alpha());
        let handle = ready(&store, "alpha").await;
        let rows = (0..200).map(|index| {
            let text = format!("{part} {index} {}", "x".repeat(300));
            store::sql!("INSERT INTO alpha__notes(body) VALUES (?1)", text)
        });
        handle.write(rows.collect()).await.unwrap();
        end_as_if_killed(store, &main_file(root.path())).await;
    }
    let main = main_file(root.path());
    let log = PathBuf::from(format!("{}-wal", main.display()));
    damage_file(&main).unwrap();
    let looks = || [&main, &log].map(|path| std::fs::metadata(path).unwrap().modified().unwrap());
    let before = (looks(), std::fs::read(&main).unwrap());
    assert!(std::fs::metadata(&log).unwrap().len() > 0);
    let store = start(root.path(), alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::Damaged);
    for _ in 0..3 {
        let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
        assert_eq!(again, Err(NotDone::StillBroken(found.clone())));
    }
    assert!(before == (looks(), std::fs::read(&main).unwrap()));
}

/// Take a lock as another process would.
fn lock(path: &Path, shared: bool) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    let file = options.mode(0o600).open(path).unwrap();
    if shared {
        file.lock_shared().unwrap();
    } else {
        file.lock().unwrap();
    }
    file
}

/// After the question was put, another process takes the database, or uses it
/// with another engine. No choice helps with that, and whoever makes one hears
/// so. When the other one has ended, the question is there again.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_is_answered_if_another_process_has_the_database() {
    let root = tempfile::tempdir().unwrap();
    break_it(root.path(), "missing", Copies::One).await;
    let store = start(root.path(), alpha());
    let found = broken(&store, "alpha").await;
    let engine = root.path().join("she3list.engine");
    let version = std::fs::read(&engine).ok();
    let (other, why) = match files() {
        Files::PerNamespace => {
            let path = root.path().join("alpha.owner.lock");
            std::fs::remove_file(&path).unwrap();
            (lock(&path, false), Waiting::OwnedElsewhere)
        }
        Files::Shared => {
            std::fs::write(&engine, "version=0.7.0\n").unwrap();
            let path = root.path().join("she3list.session.lock");
            (lock(&path, true), Waiting::OtherEngine)
        }
    };
    let namespace = store.namespace("alpha");
    let request = namespace.recover(found.found_ms, Request::RestoreSnapshot);
    let answer = tokio::time::timeout(Duration::from_secs(5), request).await;
    match answer.expect("whoever chooses gets an answer") {
        Err(NotDone::Unavailable(error)) => assert_eq!(error.why, Why::Waiting(why)),
        other => panic!("{other:?}"),
    }
    if let Some(version) = version {
        std::fs::write(&engine, version).unwrap();
    }
    drop(other);
    let handle = choose(&store, "alpha", Request::RestoreSnapshot).await;
    assert_eq!(bodies(&handle, "alpha").await, ["old"]);
}

/// Others have the file open for a moment longer. What was chosen meanwhile is
/// done when they have closed it, or refused if that takes too long.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_outlives_a_wait_for_others() {
    if files() == Files::PerNamespace {
        return; // Nobody else opens the file.
    }
    for long in [false, true] {
        let root = tempfile::tempdir().unwrap();
        break_it(root.path(), "missing", Copies::One).await;
        let mut config = config(root.path());
        if long {
            config.open_wait = Duration::from_millis(500);
        }
        let store = Store::start(config, alpha());
        let found = broken(&store, "alpha").await;
        let other = lock(&root.path().join("she3list.session.lock"), true);
        let namespace = store.namespace("alpha");
        let request = tokio::spawn({
            let namespace = namespace.clone();
            async move {
                namespace
                    .recover(found.found_ms, Request::RestoreSnapshot)
                    .await
            }
        });
        if long {
            let answer = tokio::time::timeout(Duration::from_secs(5), request).await;
            let answer = answer.expect("an answer in the end").unwrap();
            assert!(matches!(answer, Err(NotDone::Unavailable(_))), "{answer:?}");
            drop(other);
            choose(&store, "alpha", Request::RestoreSnapshot).await;
        } else {
            until("it waits for the others", || {
                namespace.state() == Some(State::Waiting(Waiting::Recovery))
            })
            .await;
            drop(other);
            let answer = tokio::time::timeout(SOON, request).await;
            assert_eq!(answer.expect("an answer").unwrap(), Ok(()));
        }
        let handle = namespace.ready().unwrap();
        assert_eq!(bodies(&handle, "alpha").await, ["old"], "{long}");
    }
}

/// Two rows that are the same, and a second migration that does not allow that.
fn strict(second: bool) -> Vec<store::Registration> {
    let own = store::Registration::new("alpha", "alpha", Overflow::Refuse)
        .migration("CREATE TABLE alpha__notes(id INTEGER PRIMARY KEY, body TEXT) STRICT;")
        .limit(store::TableLimit::RefuseBeyond {
            table: "alpha__notes",
            max_rows: 100,
        });
    vec![if second {
        own.migration("CREATE UNIQUE INDEX alpha__once ON alpha__notes(body);")
    } else {
        own
    }]
}

/// The database may be back and the namespace switched off all the same, or
/// another process may write it. Then nobody is told that all is well.
#[tokio::test(flavor = "multi_thread")]
async fn done_means_that_the_namespace_can_be_used() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), strict(false));
    let handle = ready(&store, "alpha").await;
    for _ in 0..2 {
        add(&handle, "alpha", "twice").await.unwrap();
    }
    store.snapshot().await.result.unwrap();
    assert!(store.shutdown(SOON).await);
    let main = main_file(root.path());
    fold(&main);
    let garbage = || std::fs::write(&main, "no database".repeat(1000)).unwrap();
    garbage();
    let store = start(root.path(), strict(true));
    let namespace = store.namespace("alpha");
    let found = broken(&store, "alpha").await;
    let restored = namespace
        .recover(found.found_ms, Request::RestoreSnapshot)
        .await;
    let Err(NotDone::Unavailable(error)) = restored else {
        panic!("its migration fails: {restored:?}, {:?}", namespace.state());
    };
    let refused = Why::Disabled(store::Refusal::MigrationFailed);
    assert_eq!(error.why, refused);
    assert_eq!(
        namespace.ready().err().map(|error| error.why),
        Some(refused)
    );

    // It stays switched off through all of this, until a choice brings a
    // database back that it can use.
    std::fs::remove_file(&main).unwrap();
    let found = broken(&store, "alpha").await;
    assert_eq!(
        namespace.state(),
        Some(State::Disabled(store::Refusal::MigrationFailed))
    );
    let done = namespace.recover(found.found_ms, Request::StartEmpty).await;
    assert_eq!(done, Ok(()));
    let handle = namespace.ready().expect("ready when it is done");
    assert!(bodies(&handle, "alpha").await.is_empty());
    assert!(store.shutdown(SOON).await);

    if files() == Files::PerNamespace {
        return; // `a_choice_is_answered_if_another_process_has_the_database`
    }
    garbage();
    let store = start(root.path(), strict(true));
    let found = broken(&store, "alpha").await;
    let other = lock(&root.path().join("alpha.owner.lock"), false);
    let namespace = store.namespace("alpha");
    let empty = namespace.recover(found.found_ms, Request::StartEmpty).await;
    let Err(NotDone::Unavailable(error)) = empty else {
        panic!("another process writes it: {empty:?}");
    };
    assert_eq!(error.why, Why::Waiting(Waiting::OwnedElsewhere));
    drop(other);
    ready(&store, "alpha").await;
}

/// A service that has to read its data again is not let in because of a request
/// that failed. One that succeeds lets it in.
#[tokio::test(flavor = "multi_thread")]
async fn a_fence_is_lifted_only_by_a_request_that_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let panics = |times| (0..times).for_each(|_| faults.once(Fault::CheckPanics));
    let mut config = config(root.path()).with_faults(&faults);
    config.retry = Duration::from_millis(300);
    let store = Store::start(config, alpha());
    let handle = ready(&store, "alpha").await;
    faults.once(Fault::CommitUnheard);
    let uncertain = add(&handle, "alpha", "perhaps").await;
    assert!(matches!(uncertain, Err(store::WriteError::Uncertain(_))));
    let namespace = store.namespace("alpha");
    let fenced = Some(State::Fenced);
    until("the file is open again", || store.health().open).await;

    panics(6);
    store.request_check("a look").unwrap();
    let found = broken(&store, "alpha").await;
    assert_eq!(
        (found.problem, namespace.state()),
        (Problem::Unclear, fenced)
    );
    let failed = namespace.recover(found.found_ms, Request::TryAgain).await;
    assert!(matches!(failed, Err(NotDone::StillBroken(_))), "{failed:?}");
    assert_eq!(namespace.state(), fenced);
    // The store looks again by itself.
    until("the file is open again", || store.health().open).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(namespace.state(), fenced);

    panics(3);
    store.request_check("another look").unwrap();
    let found = broken(&store, "alpha").await;
    let done = namespace.recover(found.found_ms, Request::TryAgain).await;
    assert_eq!(done, Ok(()));
    let handle = namespace.ready().expect("ready when it is done");
    assert_eq!(bodies(&handle, "alpha").await, ["perhaps"]);
}

/// The file can be opened, but the namespace cannot be prepared: another process
/// has the file for too long, or damage is met. Then the request has failed, and
/// the fence stays, also when the namespace could be prepared later.
#[tokio::test(flavor = "multi_thread")]
async fn a_fence_stays_if_the_namespace_cannot_be_prepared() {
    for fault in [Fault::PrepareBusy, Fault::PrepareErrs] {
        let root = tempfile::tempdir().unwrap();
        let faults = Faults::default();
        let mut config = config(root.path()).with_faults(&faults);
        config.open_wait = Duration::from_secs(1);
        let store = Store::start(config, alpha());
        let handle = ready(&store, "alpha").await;
        faults.once(Fault::CommitUnheard);
        let uncertain = add(&handle, "alpha", "perhaps").await;
        assert!(matches!(uncertain, Err(store::WriteError::Uncertain(_))));
        until("the file is open again", || store.health().open).await;

        (0..3).for_each(|_| faults.once(Fault::CheckPanics));
        store.request_check("a look").unwrap();
        let found = broken(&store, "alpha").await;
        assert_eq!(found.problem, Problem::Unclear);
        faults.always(fault);
        let namespace = store.namespace("alpha");
        let failed = namespace.recover(found.found_ms, Request::TryAgain).await;
        assert!(
            matches!(
                failed,
                Err(NotDone::Unavailable(_) | NotDone::StillBroken(_))
            ),
            "{fault:?}: {failed:?}"
        );
        assert_eq!(namespace.state(), Some(State::Fenced), "{fault:?}");
        faults.clear();
        if fault == Fault::PrepareErrs {
            // Damage was met again and again in a sound file, so this process
            // does not open it any more by itself.
            continue;
        }
        until("the file is open again", || store.health().open).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(namespace.state(), Some(State::Fenced), "{fault:?}");

        namespace.reopen();
        let handle = ready(&store, "alpha").await;
        assert_eq!(bodies(&handle, "alpha").await, ["perhaps"]);
    }
}

/// Nobody has to do anything if the engine only failed for a while. The store
/// looks again by itself, less and less often.
#[tokio::test(flavor = "multi_thread")]
async fn an_unclear_file_is_looked_at_again() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    let handle = ready(&store, "alpha").await;
    add(&handle, "alpha", "one").await.unwrap();
    assert!(store.shutdown(SOON).await);
    let faults = Faults::default();
    // Each look is three attempts, so the fourth look succeeds.
    (0..9).for_each(|_| faults.once(Fault::CheckPanics));
    let config = config(root.path()).with_faults(&faults);
    let retry = config.retry;
    let started = std::time::Instant::now();
    let store = Store::start(config, alpha());
    let found = broken(&store, "alpha").await;
    assert_eq!(found.problem, Problem::Unclear);
    let handle = ready(&store, "alpha").await;
    assert!(started.elapsed() >= retry * (1 + 2 + 4));
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
    assert_eq!(store.namespace("alpha").broken(), None);
    let health = store.health();
    assert!(health.last_recovery.is_none() && health.set_aside.is_empty());
}

/// The file that is there now cannot be used: a newer version of the service
/// wrote it. Then the request has failed, he hears why, and the fence stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_fence_stays_if_the_namespace_is_rejected() {
    let elsewhere = tempfile::tempdir().unwrap();
    let newer =
        notes("alpha", Overflow::Refuse).migration("CREATE INDEX alpha__i ON alpha__notes(body);");
    let store = start(elsewhere.path(), vec![newer]);
    ready(&store, "alpha").await;
    assert!(store.shutdown(SOON).await);
    fold(&main_file(elsewhere.path()));

    let root = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let mut config = config(root.path()).with_faults(&faults);
    // Nothing but the request makes the store look again.
    (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
    let store = Store::start(config, alpha());
    let handle = ready(&store, "alpha").await;
    faults.once(Fault::CommitUnheard);
    let uncertain = add(&handle, "alpha", "perhaps").await;
    assert!(matches!(uncertain, Err(store::WriteError::Uncertain(_))));
    until("the file is open again", || store.health().open).await;
    (0..3).for_each(|_| faults.once(Fault::CheckPanics));
    store.request_check("a look").unwrap();
    let found = broken(&store, "alpha").await;
    std::fs::rename(main_file(elsewhere.path()), main_file(root.path())).unwrap();
    let namespace = store.namespace("alpha");
    let failed = namespace.recover(found.found_ms, Request::TryAgain).await;
    let Err(NotDone::Unavailable(why)) = failed else {
        panic!("{failed:?}");
    };
    assert_eq!(why.why, Why::Disabled(store::Refusal::SchemaNewer));
    assert_eq!(namespace.state(), Some(State::Fenced));
}

/// An empty start was chosen, and could not even begin. To look again is a later
/// choice, so the earlier one is over, also for the next process.
#[tokio::test(flavor = "multi_thread")]
async fn trying_again_takes_an_earlier_choice_back() {
    let root = tempfile::tempdir().unwrap();
    let store = start(root.path(), alpha());
    add(&ready(&store, "alpha").await, "alpha", "one")
        .await
        .unwrap();
    assert!(store.shutdown(SOON).await);
    let main = main_file(root.path());
    fold(&main);
    let faults = Faults::default();
    faults.always(Fault::CheckPanics);
    let config = || {
        let mut config = config(root.path()).with_faults(&faults);
        (config.retry, config.poll) = (Duration::from_secs(60), Duration::from_secs(60));
        config
    };
    let store = Store::start(config(), alpha());
    let found = broken(&store, "alpha").await;
    // No name for the damaged file can be written down.
    let obstacle = PathBuf::from(format!("{}.moving", main.display()));
    std::fs::create_dir(&obstacle).unwrap();
    let failed = answer(&store, "alpha", found.found_ms, Request::StartEmpty).await;
    let Err(NotDone::StillBroken(found)) = failed else {
        panic!("{failed:?}");
    };
    std::fs::remove_dir(&obstacle).unwrap();
    let before = std::fs::read(&main).unwrap();
    let again = answer(&store, "alpha", found.found_ms, Request::TryAgain).await;
    let same = || std::fs::read(&main).is_ok_and(|now| now == before);
    assert!(matches!(again, Err(NotDone::StillBroken(_))), "{again:?}");
    assert!(same(), "at once");
    assert!(store.shutdown(SOON).await);
    let store = Store::start(config(), alpha());
    broken(&store, "alpha").await;
    assert!(same(), "at the next start");
    faults.clear();
    let handle = choose(&store, "alpha", Request::TryAgain).await;
    assert_eq!(bodies(&handle, "alpha").await, ["one"]);
}
