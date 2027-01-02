//! The question about a history that cannot be read, as the shell meets it: over the socket,
//! with the store failing on demand and the daemon waiting for two seconds instead of ten
//! minutes.
use super::*;
use crate::api::AppDaemon;
use app_api::{
    applications::{AnswerHistory, History, Persistence as Ask, PersistenceChanged},
    kept::{HistoryAnswer, HistoryQuestion, Unreadable},
    params::AnswerHistoryParams,
    refusals::{NoHistory, NotAnswered},
};
use shelllist_daemon_core::{api::Daemon as _, socket::Answer};
use shelllist_daemon_tokio::frames::{FrameLimits, FrameListener};
use std::os::unix::fs::PermissionsExt as _;
use tokio::sync::oneshot;

#[expect(
    dead_code,
    reason = "the tests of the daemons share it, and none needs all of it"
)]
#[path = "../../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;

type Peer = peer::Peer<app_api::AppDaemon>;
type Watching = peer::Watching<PersistenceChanged>;

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A daemon that can only be met at its socket.
struct Served {
    daemon: Daemon,
    history: Faults,
    runtime: TempDir,
    stop: oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Served {
    async fn start(directory: Arc<TempDir>, history: Faults) -> Self {
        Self::start_apart(directory, Faults::default(), history).await
    }

    async fn start_apart(directory: Arc<TempDir>, preferences: Faults, history: Faults) -> Self {
        let daemon = Daemon::start_apart(directory, preferences, &history).await;
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let runtime = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let listener = FrameListener::bind(runtime.path(), app_api::AppDaemon::SOCKET).await;
        let served = Arc::new(AppDaemon {
            applications: Arc::clone(&daemon.service),
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = listener
            .unwrap()
            .serve(served, FrameLimits::default(), async {
                let _ = stopped.await;
            });
        let serving = tokio::spawn(serving);
        Self {
            daemon,
            history,
            runtime,
            stop,
            serving,
        }
    }

    async fn peer(&self) -> Peer {
        let socket = self.runtime.path().join("app-daemon.sock");
        Peer::open(app_api::AppDaemon, &socket).await.unwrap()
    }

    async fn stop(self) -> Arc<TempDir> {
        let _ = self.stop.send(());
        within(self.serving).await.unwrap().unwrap();
        self.daemon.stop().await
    }

    /// The same files with a new daemon.
    async fn restart(self, history: Faults) -> Self {
        Self::start(self.stop().await, history).await
    }

    fn file(&self, end: &str) -> PathBuf {
        history_file(self.daemon.directory.path(), end)
    }
}

fn history_file(directory: &Path, end: &str) -> PathBuf {
    directory.join(format!("she3list.apphistory.{end}"))
}

fn modified_ms(file: &Path) -> i64 {
    let written = std::fs::metadata(file).unwrap().modified().unwrap();
    let since = written.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// The engine fails on the history for as long as these strike.
fn failing() -> Faults {
    let faults = Faults::default();
    faults.always(Fault::CheckPanics);
    faults
}

async fn watch(peer: &mut Peer) -> Watching {
    peer.watch::<PersistenceChanged>(&()).await.unwrap()
}

async fn question(states: &mut Watching) -> HistoryQuestion {
    let asked = states.until(|now| now.history.is_some()).await.unwrap();
    assert_eq!(asked.databases.parts[0].state, State::Without);
    asked.history.unwrap()
}

/// The history is in use, and the last thing that is told of it.
async fn readable(states: &mut Watching) -> Kept {
    let ready = |now: &Kept| {
        let parts = &now.databases.parts;
        parts.iter().all(|part| part.state == State::Ready)
    };
    let now = states.until(ready).await.unwrap();
    assert_eq!(now.history, None, "{now:?}");
    now
}

async fn answer(
    peer: &mut Peer,
    about: &HistoryQuestion,
    answer: HistoryAnswer,
) -> Answer<Kept, NotAnswered> {
    let params = AnswerHistoryParams {
        question: about.since_ms,
        answer,
    };
    peer.call::<AnswerHistory>(&params).await.unwrap()
}

async fn points(peer: &mut Peer) -> Answer<usize, NoHistory> {
    let params = ResourceHistoryParams::of(EDITOR);
    let page = peer.call::<History>(&params).await.unwrap();
    page.map(|page| page.points.len())
}

const WAIT: HistoryAnswer = HistoryAnswer::Wait;
const BEGIN_EMPTY: HistoryAnswer = HistoryAnswer::BeginEmpty;

const fn said<T>(why: NotAnswered) -> Answer<T, NotAnswered> {
    Err(Refused::Said(why))
}

/// A directory in which the store has asked about the history, and then the file went away. Only
/// its log is left.
async fn missing() -> Arc<TempDir> {
    let earlier = Fixture::with(used(true).await, failing());
    let mut changes = earlier.storage.changes().unwrap();
    within(changes.wait_for(|_| earlier.storage.is_asked_about()))
        .await
        .unwrap();
    let directory = earlier.close().await;
    std::fs::remove_file(history_file(directory.path(), "db")).unwrap();
    std::fs::write(history_log(directory.path()), "what is left").unwrap();
    directory
}

/// A history that was replaced yesterday and is damaged, and beside it the log of another
/// database.
async fn damaged_again() -> Arc<TempDir> {
    let directory = with_its_log_away().await;
    let other = used(false).await;
    let [from, to] = [&other, &directory].map(|it| history_file(it.path(), "db"));
    std::fs::remove_file(&to).unwrap();
    std::fs::copy(from, to).unwrap();
    std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
    replaced_before(directory.path(), DAY);
    directory
}

/// Every reason that the person is asked about, and everything that is known. Whoever comes
/// later is told the same at once.
#[tokio::test]
async fn the_question_about_the_history_is_told_with_its_reason() {
    let causes = [
        Unreadable::Unclear,
        Unreadable::DamagedAgain,
        Unreadable::Missing,
    ];
    futures::future::join_all(causes.map(|why| async move {
        let faults = Faults::default();
        let directory = match why {
            Unreadable::Unclear => {
                faults.always(Fault::CheckPanics);
                used(true).await
            }
            Unreadable::DamagedAgain => {
                faults.always(Fault::CheckErrs);
                damaged_again().await
            }
            Unreadable::Missing => missing().await,
        };
        // The log counts as well, unless it is that of another database.
        let counted: &[&str] = match why {
            Unreadable::Unclear => &["db", "db-wal"],
            Unreadable::DamagedAgain => &["db"],
            Unreadable::Missing => &["db-wal"],
        };
        let written = counted
            .iter()
            .map(|end| modified_ms(&history_file(directory.path(), end)));
        let written = written.max().unwrap();
        let began = i64::try_from(now_milliseconds()).unwrap();
        let served = Served::start(directory, faults).await;
        let mut peer = served.peer().await;
        let asked = question(&mut watch(&mut peer).await).await;
        let now = i64::try_from(now_milliseconds()).unwrap();
        assert!((began..=now).contains(&asked.since_ms), "{asked:?}");
        let expected = HistoryQuestion {
            since_ms: asked.since_ms,
            why,
            last_write_ms: written,
            until_ms: written + WEEK_MS,
            log_deleted: why == Unreadable::DamagedAgain,
            waits_since_ms: None,
        };
        assert_eq!(asked, expected);
        assert_eq!(
            points(&mut peer).await,
            Err(Refused::Said(NoHistory::Unavailable))
        );

        longer_than_a_question().await;
        let mut late = served.peer().await;
        let first = watch(&mut late).await.state().await.unwrap();
        assert_eq!(first.history, Some(expected.clone()), "nobody has answered");
        let told = late.call::<Ask>(&()).await.unwrap().unwrap();
        assert_eq!(told.history, Some(expected));
        assert_eq!(
            told.databases.question, None,
            "that is about the preferences"
        );
        served.stop().await;
    }))
    .await;
}

/// The person waits. That is told from then on, also after a restart, and the history comes back
/// with everything when it can be read.
#[tokio::test]
async fn a_person_who_waits_is_not_asked_again_at_the_next_start() {
    let served = Served::start(used(true).await, failing()).await;
    let mut peer = served.peer().await;
    let asked = question(&mut watch(&mut peer).await).await;
    let answered = answer(&mut peer, &asked, WAIT).await.unwrap();
    let waits = answered.history.unwrap();
    assert!(waits.waits_since_ms >= Some(asked.since_ms), "{waits:?}");
    let expected = HistoryQuestion {
        waits_since_ms: waits.waits_since_ms,
        ..asked
    };
    assert_eq!(waits, expected, "nothing else is another");
    // Said twice it is the same.
    let again = answer(&mut peer, &waits, WAIT).await.unwrap();
    assert_eq!(again.history.as_ref(), Some(&waits));

    let served = served.restart(failing()).await;
    let mut peer = served.peer().await;
    let mut states = watch(&mut peer).await;
    assert_eq!(question(&mut states).await, waits);
    longer_than_a_question().await;
    served.history.clear();
    let back = readable(&mut states).await;
    assert_eq!(back.databases, Persistence::ready(None));
    assert_eq!(points(&mut peer).await, Ok(1));
    // And then there is nothing left of it.
    let served = served.restart(failing()).await;
    let mut peer = served.peer().await;
    let next = question(&mut watch(&mut peer).await).await;
    assert!(next.since_ms > waits.since_ms && next.waits_since_ms.is_none());
    served.stop().await;
}

/// The question is open when the daemon ends, and nobody has answered. It is the same one at the
/// next start, with what was told of a log that only the first one has seen.
#[tokio::test]
async fn an_open_question_about_the_history_outlasts_a_restart() {
    let faults = Faults::default();
    faults.always(Fault::CheckErrs);
    let served = Served::start(damaged_again().await, faults.clone()).await;
    let mut peer = served.peer().await;
    let asked = question(&mut watch(&mut peer).await).await;
    assert!(asked.log_deleted);
    let served = served.restart(faults).await;
    let mut peer = served.peer().await;
    assert_eq!(question(&mut watch(&mut peer).await).await, asked);
    served.stop().await;
}

/// A file in which nothing can be read, written so long ago, a day after the one before it was
/// replaced. The engine works, so an empty one that takes its place can be used.
async fn ruined(age: Duration) -> Arc<TempDir> {
    let directory = with_its_log_away().await;
    break_history(directory.path());
    std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
    age_history(directory.path(), age);
    replaced_before(directory.path(), DAY);
    directory
}

/// The history began empty at this moment or later, nothing of the old one is left, and usage is
/// recorded again.
async fn begun_empty(served: &Served, peer: &mut Peer, now: &Kept, since_ms: i64) {
    assert_eq!(now.history, None, "{now:?}");
    let part = &now.databases.parts[0];
    assert_eq!(part.state, State::Ready, "{now:?}");
    let recovery = part.last_recovery.as_ref().unwrap();
    assert!(recovery.at_ms >= since_ms, "{recovery:?}");
    assert_eq!((recovery.restored_from_ms, recovery.kept.len()), (None, 0));
    assert!(!recovery.reason.is_empty());
    let file = std::fs::read(served.file("db")).unwrap();
    assert!(!file.starts_with(b"not a database"));
    assert_eq!(files(served.daemon.directory.path(), "unreadable"), [""; 0]);
    assert_eq!(points(peer).await, Ok(0));
    served.daemon.record().await;
    assert_eq!(points(peer).await, Ok(1));
    assert_eq!(
        served.daemon.category().await,
        "code",
        "nobody chose another"
    );
}

/// The person gives the history up, at once or after having chosen to wait. It is deleted and
/// begins empty as if the daemon had done it alone. Whoever answers after that, about the same
/// question, is told that it is over, and nothing happens to the new one.
#[tokio::test]
async fn a_person_can_begin_an_empty_history_also_after_waiting() {
    futures::future::join_all([false, true].map(|waits| async move {
        let served = Served::start(ruined(Duration::ZERO).await, Faults::default()).await;
        let (mut peer, mut other) = (served.peer().await, served.peer().await);
        let mut states = watch(&mut other).await;
        let asked = question(&mut states).await;
        if waits {
            answer(&mut peer, &asked, WAIT).await.unwrap();
        }
        assert!(
            std::fs::read(served.file("db"))
                .unwrap()
                .starts_with(b"not a database")
        );
        let begun = answer(&mut peer, &asked, BEGIN_EMPTY).await.unwrap();
        begun_empty(&served, &mut peer, &begun, asked.since_ms).await;
        assert_eq!(readable(&mut states).await, begun);
        for late in [BEGIN_EMPTY, WAIT] {
            let refused = answer(&mut other, &asked, late).await;
            assert_eq!(refused, said(NotAnswered::BegunEmpty));
        }
        assert_eq!(points(&mut peer).await, Ok(1), "the new one stays");

        let served = served.restart(Faults::default()).await;
        let mut peer = served.peer().await;
        let now = readable(&mut watch(&mut peer).await).await;
        let [now, begun] = [now, begun].map(|it| it.databases.parts[0].last_recovery.clone());
        assert_eq!(now, begun, "it is still told what was replaced");
        served.stop().await;
    }))
    .await;
}

/// Two give it up at the same moment. One of them does it, and the other one is told so.
#[tokio::test]
async fn of_two_who_give_the_history_up_one_is_told_that_it_is_done() {
    let served = Served::start(ruined(Duration::ZERO).await, Faults::default()).await;
    let (mut one, mut two) = (served.peer().await, served.peer().await);
    let asked = question(&mut watch(&mut one).await).await;
    let (first, second) = tokio::join!(
        answer(&mut one, &asked, BEGIN_EMPTY),
        answer(&mut two, &asked, BEGIN_EMPTY),
    );
    let (done, refused) = if first.is_ok() {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(refused, said(NotAnswered::BegunEmpty));
    begun_empty(&served, &mut one, &done.unwrap(), asked.since_ms).await;
    served.stop().await;
}

/// The history can be read again when the answer comes: the daemon has seen that, or only the
/// last look before the file would be deleted finds it. Nothing is deleted.
#[tokio::test]
async fn a_history_that_can_be_read_again_is_not_given_up_by_a_late_answer() {
    let served = Served::start(used(true).await, failing()).await;
    let mut peer = served.peer().await;
    let mut states = watch(&mut peer).await;
    let asked = question(&mut states).await;
    served.history.clear();
    readable(&mut states).await;
    for late in [BEGIN_EMPTY, WAIT] {
        let refused = answer(&mut peer, &asked, late).await;
        assert_eq!(refused, said(NotAnswered::Readable));
    }
    assert_eq!(points(&mut peer).await, Ok(1));

    let served = served.restart(failing()).await;
    let mut peer = served.peer().await;
    let asked = question(&mut watch(&mut peer).await).await;
    served.history.clear();
    let refused = answer(&mut peer, &asked, BEGIN_EMPTY).await;
    assert_eq!(refused, said(NotAnswered::Readable));
    assert_eq!(points(&mut peer).await, Ok(1));
    let now = peer.call::<Ask>(&()).await.unwrap().unwrap();
    assert_eq!(
        (now.databases, now.history),
        (Persistence::ready(None), None)
    );
    served.stop().await;
}

/// An answer to a question that is another one by now.
#[tokio::test]
async fn an_answer_for_another_question_about_the_history_does_nothing() {
    let served = Served::start(ruined(Duration::ZERO).await, Faults::default()).await;
    let mut peer = served.peer().await;
    let asked = question(&mut watch(&mut peer).await).await;
    let old = HistoryQuestion {
        since_ms: asked.since_ms - 1,
        ..asked.clone()
    };
    for late in [BEGIN_EMPTY, WAIT] {
        let refused = answer(&mut peer, &old, late).await;
        assert_eq!(refused, said(NotAnswered::Another));
    }
    let now = peer.call::<Ask>(&()).await.unwrap().unwrap();
    assert_eq!(now.history, Some(asked));
    assert!(
        std::fs::read(served.file("db"))
            .unwrap()
            .starts_with(b"not a database")
    );
    served.stop().await;
}

/// Nobody answers, or the person waits: when nothing in the file would be shown any more the
/// daemon gives it up, as it did before there was a question.
#[tokio::test]
async fn the_seven_days_end_the_question_about_the_history_without_an_answer() {
    const LEFT: Duration = Duration::from_secs(8);
    futures::future::join_all([false, true].map(|waits| async move {
        let served = Served::start(ruined(DAY * 7 - LEFT).await, Faults::default()).await;
        let mut peer = served.peer().await;
        let mut states = watch(&mut peer).await;
        let asked = question(&mut states).await;
        if waits {
            answer(&mut peer, &asked, WAIT).await.unwrap();
        }
        let now = readable(&mut states).await;
        begun_empty(&served, &mut peer, &now, asked.until_ms).await;
        for late in [BEGIN_EMPTY, WAIT] {
            let refused = answer(&mut peer, &asked, late).await;
            assert_eq!(refused, said(NotAnswered::BegunEmpty));
        }
        served.stop().await;
    }))
    .await;
}

/// In these cases nobody knows anything that a person could decide, or there is nothing left to
/// decide about. An answer is refused, and the file stays as it is.
#[tokio::test]
async fn what_says_nothing_about_the_history_is_no_question() {
    let cases = ["another process", "the disk", "another engine", "too old"];
    futures::future::join_all(cases.map(|case| async move {
        let faults = Faults::default();
        let directory = used(true).await;
        let mut first = None;
        match case {
            "another process" => {
                let daemon = Daemon::start_on(Arc::clone(&directory), Faults::default()).await;
                daemon.until(State::Ready).await;
                first = Some(daemon);
            }
            "the disk" => faults.always(Fault::Open),
            "another engine" => {
                break_history(directory.path());
                another_engine(directory.path(), "she3list.apphistory");
            }
            _ => {
                age_history(directory.path(), DAY * 7);
                faults.always(Fault::CheckPanics);
            }
        }
        let served = Served::start(directory, faults).await;
        let mut peer = served.peer().await;
        let away = |now: &Kept| {
            assert_eq!(now.history, None, "{case}");
            let part = now.databases.parts.first();
            part.is_some_and(|it| it.state == State::Without && !it.detail.contains("being opened"))
        };
        watch(&mut peer).await.until(away).await.unwrap();
        let none = HistoryQuestion {
            since_ms: 1,
            why: Unreadable::Unclear,
            last_write_ms: 1,
            until_ms: 1,
            log_deleted: false,
            waits_since_ms: None,
        };
        let before = std::fs::read(served.file("db")).unwrap();
        for choice in [BEGIN_EMPTY, WAIT] {
            let refused = answer(&mut peer, &none, choice).await;
            assert_eq!(refused, said(NotAnswered::Unavailable), "{case}");
        }
        assert!(
            std::fs::read(served.file("db")).unwrap() == before,
            "{case}"
        );
        served.stop().await;
        if let Some(first) = first {
            first.stop().await;
        }
    }))
    .await;
}

/// The preferences cannot be changed, or wait for the person themselves. That the person waits
/// for the history cannot be written down then, and they are told so. The question stays, and to
/// begin empty is still possible.
#[tokio::test]
async fn nobody_is_told_that_the_daemon_remembers_what_it_cannot_write_down() {
    futures::future::join_all([false, true].map(|broken| async move {
        let directory = ruined(Duration::ZERO).await;
        let preferences = Faults::default();
        if broken {
            break_file(directory.path(), Problem::Damaged);
        } else {
            preferences.always(Fault::Write);
        }
        let served = Served::start_apart(directory, preferences, Faults::default()).await;
        let mut peer = served.peer().await;
        let asked = question(&mut watch(&mut peer).await).await;
        let refused = answer(&mut peer, &asked, WAIT).await;
        assert_eq!(refused, said(NotAnswered::NotStored));
        let now = peer.call::<Ask>(&()).await.unwrap().unwrap();
        assert_eq!(now.history.as_ref(), Some(&asked));
        assert_eq!(now.databases.question.is_some(), broken);
        let begun = answer(&mut peer, &asked, BEGIN_EMPTY).await.unwrap();
        begun_empty(&served, &mut peer, &begun, asked.since_ms).await;
        served.stop().await;
    }))
    .await;
}

/// Nobody knows whether it was written down that the person waits. The answer says so, and what
/// is told after that is what is stored.
#[tokio::test]
async fn an_uncertain_answer_about_the_history_is_answered_as_such() {
    for (fault, waits) in [(Fault::CommitUnheard, true), (Fault::CommitLost, false)] {
        let served = Served::start(used(true).await, failing()).await;
        let mut peer = served.peer().await;
        let mut states = watch(&mut peer).await;
        let asked = question(&mut states).await;
        // The question itself is written down, and the next write is the answer.
        within(async {
            while served
                .daemon
                .service
                .databases
                .preferences
                .counts()
                .committed
                == 0
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        served.daemon.faults.once(fault);
        let unsure = answer(&mut peer, &asked, WAIT).await;
        assert_eq!(
            unsure,
            Err(Refused::Unknown(Unknown::Unconfirmed)),
            "{fault:?}"
        );
        if waits {
            let stored = |now: &Kept| {
                let asked = now.history.as_ref();
                asked.is_some_and(|it| it.waits_since_ms.is_some())
            };
            states.until(stored).await.unwrap();
        } else {
            let answered = answer(&mut peer, &asked, WAIT).await.unwrap();
            assert!(answered.history.unwrap().waits_since_ms.is_some());
        }
        served.stop().await;
    }
}

/// The person gives the history up, and the engine fails on the new file as well. That is not
/// told as done, and it is another question, about another file.
#[tokio::test]
async fn a_new_history_that_cannot_be_read_either_is_the_next_question() {
    let served = Served::start(used(true).await, failing()).await;
    let mut peer = served.peer().await;
    let mut states = watch(&mut peer).await;
    let asked = question(&mut states).await;
    let refused = answer(&mut peer, &asked, BEGIN_EMPTY).await;
    assert_eq!(refused, said(NotAnswered::NotDone));
    let another = |now: &Kept| {
        let now = now.history.as_ref();
        now.is_some_and(|now| now.since_ms > asked.since_ms)
    };
    states.until(another).await.unwrap();
    let late = answer(&mut peer, &asked, BEGIN_EMPTY).await;
    assert_eq!(late, said(NotAnswered::Another));
    served.history.clear();
    readable(&mut states).await;
    assert_eq!(points(&mut peer).await, Ok(0));
    served.stop().await;
}
