//! The daemon's two databases in the project store, each with a file of its own:
//! `app` with what the person chose, and `apphistory` with the usage of the last days.
//! Either can be away while the other is in use, and no transaction is about both.
//!
//! The daemon runs with or without it. Whoever wants to read or write asks for it each
//! time and says what happens when it is not there. What is wrong with it, and a
//! person's answer, go over the socket as `app_api::kept`.
use std::{path::PathBuf, sync::Arc, time::Duration};

use app_api::kept::Unreadable;
use shelllist_daemon_core::persistence::{
    Choice, Choose, Part, Persistence, Problem, Question, Recovery, State,
};
use store::{
    Broken, Copies, FileHealth, Namespace, NotDone, Overflow, ReadError, Ready, Registration,
    Request, Row, SetAsideLog, Statement, Store, StoreConfig, TableLimit, Unavailable, Waiting,
    Why, WriteError, Written,
};
use tokio::sync::{Mutex, MutexGuard, watch};

pub(crate) mod question;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a question about the usage stays open before the daemon answers it, and how often it
/// has the store look again while the usage in the file may still be shown. Most of what keeps
/// the engine from a sound file passes in that time. A file of another engine waits as long,
/// because the store says so after one look, and also if the engine only panicked.
const EMPTY_AFTER: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 600 });
/// The energy is kept for so many days, and the graphs for one.
const ENERGY_DAYS: u32 = 7;
/// A history that was written last so long ago has nothing any more that is shown.
const WORTHLESS_AFTER_MS: i64 = ENERGY_DAYS as i64 * 24 * 60 * 60 * 1000;
/// How long an answer that could not be carried out waits before the next one.
const ANSWER_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// What is said of a history that is away and not given up yet. Then comes the day.
const KEEPS_TRYING: &str = "it is not given up while something in it may still be shown, so the \
                            daemon keeps trying until";
/// What is said of a database that the store has opened without its log.
const LAST_CHANGES_LOST: &str = "the last changes are lost: their log, the file with the ending \
                                 `-wal`, was deleted or replaced before they were in the \
                                 database; everything older is there";
/// What is said of each log that the store has set aside, for as long as it is there.
const FOREIGN_LOG: &str = "a log that does not belong to this state of the database was set aside \
                           and not read; what is in it is not in the database";
/// What is said if the store has deleted one instead, until the daemon ends.
const DELETED_LOG: &str = "another file is in the place of the database, and the log of the old \
                           one, the file with the ending `-wal`, was still beside it; it was not \
                           read and is deleted, because nothing of a database that is gone is \
                           kept here";

/// What the person chose. A released migration is never edited: add another. The first one
/// was rewritten, when the list of programs went out of it and when the fields became columns,
/// because it had never been
/// on `main` and had never run outside of tests. Once it is on `main` nobody may do that again.
fn preferences() -> Registration {
    Registration::new("app", "she3list.app", Overflow::Refuse)
        .migration(include_str!("persistence/preferences-1.sql"))
        .migration(include_str!("persistence/preferences-2.sql"))
        // Its rows are counted before every commit, so this is a small table.
        .limit(TableLimit::RefuseBeyond {
            table: "app__preferences",
            max_rows: 100_000,
        })
        .limit(TableLimit::RefuseBeyond {
            table: "app__history_question",
            max_rows: 1,
        })
}

/// The usage of the last days. It is on disk so that it outlasts a restart, and in no
/// copy: a damaged file is deleted and begins empty, without a question. One whose log alone
/// is missing is kept.
fn history() -> Registration {
    let aging = |table, order_by, days| TableLimit::KeepNewest {
        table,
        order_by,
        max_rows: 1_000_000,
        max_age: Some(DAY * days),
    };
    Registration::new("apphistory", "she3list.apphistory", Overflow::Refuse)
        .migration(include_str!("persistence/history-1.sql"))
        .limit(aging("apphistory__resource_points", "timestamp_ms", 1))
        .limit(aging("apphistory__cursor_epochs", "last_ms", 1))
        .limit(aging(
            "apphistory__energy_points",
            "timestamp_ms",
            ENERGY_DAYS,
        ))
        .large_writes()
        .copies(Copies::Never)
}

/// Everything that the daemon registers with the store.
pub fn registrations() -> Vec<Registration> {
    vec![preferences(), history()]
}

/// Access to both files, for as long as the daemon runs.
pub(crate) struct Databases {
    pub(crate) preferences: Arc<Storage>,
    pub(crate) history: Arc<Storage>,
}

impl Databases {
    /// Never waits and never fails. Without a configuration there are no databases.
    ///
    /// A store for each file: they are the same either way, with a writer and a lock of
    /// their own, and what one of these says is about one file.
    pub(crate) fn start(config: Option<StoreConfig>) -> Self {
        Self::apart(config.clone(), config)
    }

    fn apart(first: Option<StoreConfig>, second: Option<StoreConfig>) -> Self {
        Self {
            preferences: Storage::start(first, preferences(), Answers::Person),
            history: Storage::start(second, history(), Answers::Daemon(EMPTY_AFTER)),
        }
    }
}

/// Who answers when the store asks what to do about a file that cannot be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    Person,
    /// See [`Storage::answer_unasked`]. A question is open for so long before the daemon gives a
    /// file up. The person can do it sooner, while [`Storage::look`] has something
    /// [`Unread`].
    Daemon(Duration),
}

/// How the file is now, for whoever asks the person about it.
pub(crate) enum Look {
    Readable,
    /// Nobody knows yet, or not at this moment.
    Looking,
    /// There is none for a reason that is no question to the person.
    Away,
    Unreadable(Unread),
}

/// What is wrong with a history that is not given up yet.
pub(crate) struct Unread {
    /// The name that the store has for its question now.
    pub(crate) found_ms: i64,
    pub(crate) why: Unreadable,
    pub(crate) last_write_ms: i64,
    pub(crate) until_ms: i64,
    pub(crate) log_deleted: bool,
}

/// How the store ends the reason if another engine wrote the file. It is no help once that
/// file is deleted.
const GOING_BACK: &str = "; going back to that version may help";

/// Access to one of them.
pub(crate) struct Storage {
    answers: Answers,
    store: Option<Store>,
    namespace: Option<Namespace>,
    /// Held while an answer is carried out. The store takes one at a time, and the person's
    /// must not be refused because the daemon has the file looked at again just then.
    answering: Mutex<()>,
    /// How long each write took, for the measurements.
    #[cfg(test)]
    times: std::sync::Mutex<Vec<Duration>>,
    /// A fault that strikes after so many writes.
    #[cfg(test)]
    armed: std::sync::Mutex<Option<(u32, testing::Fault, testing::Faults)>>,
}

impl Storage {
    fn start(
        config: Option<StoreConfig>,
        registration: Registration,
        answers: Answers,
    ) -> Arc<Self> {
        let name = registration.name;
        let store = config.map(|config| Store::start(config, vec![registration]));
        let namespace = store.as_ref().map(|store| store.namespace(name));
        Arc::new(Self {
            answers,
            namespace,
            store,
            answering: Mutex::default(),
            #[cfg(test)]
            times: std::sync::Mutex::default(),
            #[cfg(test)]
            armed: std::sync::Mutex::default(),
        })
    }

    /// Whoever keeps something in memory that is also in the database reads it again when
    /// [`Ready::opening`] is another number: the store can take up another file without being
    /// asked, and be ready again before anybody looks.
    pub(crate) fn ready(&self) -> Result<Ready, Unavailable> {
        match &self.namespace {
            Some(namespace) => namespace.ready(),
            None => Err(Unavailable {
                why: Why::NotRegistered,
                detail: "there is no state directory to keep it in".into(),
            }),
        }
    }

    /// Wait while the database is being opened, but no longer than `limit`: at the start,
    /// where an ordinary opening takes a moment, and at the end, where a write with an
    /// unknown outcome may have closed it.
    pub(crate) async fn opened(&self, limit: Duration) {
        self.unfence();
        let Some(mut changes) = self.changes() else {
            return;
        };
        let opening = async {
            loop {
                changes.borrow_and_update();
                let error = self.ready().err();
                let soon = error.is_some_and(|error| comes_soon(&error) || self.goes_on(&error));
                if !soon || changes.changed().await.is_err() {
                    return;
                }
            }
        };
        let _ = tokio::time::timeout(limit, opening).await;
    }

    /// Store all of it or nothing. If nobody can say which, the database is opened again
    /// and has another [`Ready::opening`].
    ///
    /// Statements are made from what was read, so `ready` is the handle from that time. The
    /// store refuses it once the database was gone, also when it is back.
    pub(crate) async fn write(
        &self,
        ready: &Ready,
        statements: Vec<Statement>,
    ) -> Result<Written, WriteError> {
        // Whoever stops waiting does not hear of an uncertain write. The next one who asks
        // is told that the namespace is fenced, and the caretaker opens it again.
        #[cfg(test)]
        self.strike_in_its_turn();
        #[cfg(test)]
        let began = std::time::Instant::now();
        let result = ready.write(statements).await;
        #[cfg(test)]
        self.times.lock().unwrap().push(began.elapsed());
        if let Err(WriteError::Uncertain(why)) = &result {
            tracing::warn!(%why, "nobody knows whether a write was stored; reading again");
            self.reopen();
        }
        result
    }

    pub(crate) async fn read(
        &self,
        statements: Vec<Statement>,
    ) -> Result<Vec<Vec<Row>>, ReadError> {
        self.ready()?.query_all(statements).await
    }

    fn reopen(&self) {
        if let Some(namespace) = &self.namespace {
            namespace.reopen();
        }
    }

    /// Open the database again after a write that nobody waited for had an unknown end.
    pub(crate) fn unfence(&self) {
        if self.ready().is_err_and(|error| error.why == Why::Fenced) {
            self.reopen();
        }
    }

    pub(crate) fn changes(&self) -> Option<watch::Receiver<u64>> {
        self.namespace.as_ref()?.changes()
    }

    /// The state as it goes over the socket.
    pub(crate) fn state(&self) -> Persistence {
        // First why the database is away, and then what is known of its file: the store says what
        // it has deleted before it says that it cannot open the database.
        let ready = self.ready();
        let file = self.file();
        let last_recovery = file.as_ref().and_then(last_recovery);
        let replaced = last_recovery.as_ref().map(|last| last.at_ms);
        let Err(error) = ready else {
            return Persistence {
                detail: file.as_ref().map(remarks).unwrap_or_default(),
                ..Persistence::ready(last_recovery)
            };
        };
        let broken = self.namespace.as_ref().and_then(Namespace::broken);
        let broken = broken.filter(|_| error.why == Why::Waiting(Waiting::Choice));
        let person = self.answers == Answers::Person;
        Persistence {
            state: if person && broken.is_some() {
                State::Broken
            } else {
                State::Without
            },
            detail: {
                let (why, until) = match &broken {
                    // The store's text ends with what can be chosen.
                    Some(broken) if !person => {
                        let until = kept_until(broken, replaced)
                            .map(|until| format!("{KEEPS_TRYING} {} (UTC)", day(until)));
                        (broken.detail.clone(), until)
                    }
                    _ => (reason(&error), None),
                };
                // Whatever the matter is now, and whoever is asked about it.
                let deleted = file.is_some_and(|file| file.deleted_log);
                std::iter::once(why)
                    .chain(until)
                    .chain(deleted.then(|| DELETED_LOG.to_owned()))
                    .collect::<Vec<_>>()
                    .join("; ")
            },
            retrying: match (&broken, error.why) {
                (Some(broken), _) => {
                    !person
                        || matches!(
                            broken.problem,
                            store::Problem::Unclear
                                | store::Problem::ForeignLog
                                | store::Problem::MissingLog
                        )
                }
                (None, why) => matches!(why, Why::Waiting(_) | Why::Fenced),
            },
            question: broken.as_ref().filter(|_| person).map(ask),
            last_recovery,
            parts: Vec::new(),
        }
    }

    /// The same as a part of what the daemon keeps, unless there is nothing to say.
    pub(crate) fn part(&self, name: &str) -> Option<Part> {
        let now = self.state();
        let quiet = now == Persistence::ready(None);
        (!quiet).then(|| Part {
            name: name.into(),
            state: now.state,
            detail: now.detail,
            retrying: now.retrying,
            last_recovery: now.last_recovery,
        })
    }

    /// The store waits for an answer that the daemon gives at once, or has one and carries it
    /// out: then the question is gone a moment before the store says that it opens the database.
    fn goes_on(&self, error: &Unavailable) -> bool {
        let broken = self.namespace.as_ref().and_then(Namespace::broken);
        error.why == Why::Waiting(Waiting::Choice)
            && broken.is_none_or(|broken| self.answers != Answers::Person && only_the_log(&broken))
    }

    /// Whether the person can choose what becomes of a history that cannot be read.
    pub(crate) fn look(&self) -> Look {
        let Err(error) = self.ready() else {
            return Look::Readable;
        };
        if comes_soon(&error) {
            return Look::Looking;
        }
        if error.why != Why::Waiting(Waiting::Choice) {
            return Look::Away;
        }
        let Some(broken) = self.namespace.as_ref().and_then(Namespace::broken) else {
            // An answer is carried out.
            return Look::Looking;
        };
        let why = match broken.problem {
            store::Problem::Unclear => Unreadable::Unclear,
            store::Problem::Damaged => Unreadable::DamagedAgain,
            store::Problem::Missing => Unreadable::Missing,
            store::Problem::OtherEngine
            | store::Problem::ForeignLog
            | store::Problem::MissingLog => return Look::Away,
        };
        let worth = shown_until(&broken, self.replaced_ms());
        let (Some(until_ms), Some(last_write_ms)) = (worth, broken.last_write_ms) else {
            return Look::Away;
        };
        Look::Unreadable(Unread {
            found_ms: broken.found_ms,
            why,
            last_write_ms,
            until_ms,
            log_deleted: self.file().is_some_and(|file| file.deleted_log),
        })
    }

    /// The turn to answer about the file. See [`Storage::give_up`].
    pub(crate) async fn answering(&self) -> MutexGuard<'_, ()> {
        self.answering.lock().await
    }

    /// Begin empty because the person has chosen so. `false`: the file could be read at the last
    /// look, and is kept.
    pub(crate) async fn give_up(
        &self,
        found_ms: i64,
        _turn: &MutexGuard<'_, ()>,
    ) -> Result<bool, NotDone> {
        let namespace = self.namespace.as_ref().ok_or(NotDone::NotBroken)?;
        let before = self.replaced_ms();
        let begun = namespace.recover(found_ms, Request::StartEmpty);
        self.setting_aside(begun).await?;
        Ok(self.replaced_ms() != before)
    }

    /// What the store knows of the file beside what it says of the namespace.
    fn file(&self) -> Option<FileHealth> {
        self.store.as_ref()?.health().files.pop()
    }

    /// When the database was replaced last.
    pub(crate) fn replaced_ms(&self) -> Option<i64> {
        self.file()?.last_recovery.map(|last| last.at_ms)
    }

    /// Have the store carry out an answer, and write down which logs it has set aside for it.
    async fn setting_aside(
        &self,
        answer: impl Future<Output = Result<(), NotDone>>,
    ) -> Result<(), NotDone> {
        let logs = || {
            self.file()
                .map(|file| file.foreign_logs)
                .unwrap_or_default()
        };
        let before = logs();
        let done = answer.await;
        for log in logs().iter().filter(|log| !before.contains(log)) {
            tracing::warn!("{}", remark(log));
        }
        done
    }

    /// Carry out what a person chose. The work goes on if the caller goes away.
    pub(crate) async fn choose(&self, answer: Choose) -> Result<(), NotDone> {
        let namespace = self.namespace.clone();
        let Some(namespace) = namespace else {
            return Err(self.ready().err().map_or(NotDone::NotBroken, NotDone::from));
        };
        let request = match answer.choice {
            Choice::RestoreSnapshot => Request::RestoreSnapshot,
            Choice::StartEmpty => Request::StartEmpty,
            Choice::TryAgain => Request::TryAgain,
        };
        self.setting_aside(namespace.recover(answer.question, request))
            .await
    }

    /// Answer for the person, for data that is worthless after a few days. Never returns while
    /// there is a store. While something in the file may still be shown the person can answer as
    /// well, see [`Storage::look`], and nobody has to.
    ///
    /// If only the log is missing, or one lies there that is not its own, the database stays: it
    /// goes on at once without the one, and the other is set aside.
    ///
    /// Otherwise the file is deleted and the database begins empty. The store does the same by
    /// itself for damage, but asks if the engine fails on a file that may be sound, if another
    /// engine wrote the file and this one cannot read it, and if the new file is damaged as
    /// well. Only a question that was open for [`EMPTY_AFTER`] is answered so, and only if
    /// nothing in the file would be shown any more ([`kept_until`]). Until then the store looks
    /// again and again. Damage that the store finds when the daemon has answered for the log is
    /// answered at once, unless the history was replaced a short time ago and may still be shown.
    /// It also looks once more before it deletes anything: a file that can be
    /// read again is kept. It asks nothing while another process has the file, the disk is full
    /// or the file cannot be opened for another reason, so none of these gives a file up.
    pub(crate) async fn answer_unasked(self: Arc<Self>) {
        let (Some(namespace), Some(mut changes)) = (&self.namespace, self.changes()) else {
            return;
        };
        let Answers::Daemon(patience) = self.answers else {
            return;
        };
        loop {
            changes.borrow_and_update();
            let Some(broken) = namespace.broken() else {
                if changes.changed().await.is_err() {
                    return;
                }
                continue;
            };
            if only_the_log(&broken) {
                self.go_on_without_the_log(namespace, &broken).await;
                continue;
            }
            let another = async {
                while changes.changed().await.is_ok() {
                    let open = namespace.broken();
                    if open.is_none_or(|open| open.found_ms != broken.found_ms) {
                        return true;
                    }
                }
                false
            };
            match tokio::time::timeout(patience, another).await {
                Ok(true) => continue,
                Ok(false) => return,
                Err(_) => {}
            }
            if kept_until(&broken, self.replaced_ms()).is_some() {
                // The store does not look at every file again by itself.
                let _turn = self.answering().await;
                let again = namespace.recover(broken.found_ms, Request::TryAgain);
                if let Err(error) = again.await {
                    tracing::info!(%error, "a database that may still be of use cannot be opened");
                }
                continue;
            }
            self.begin_empty(namespace, &broken).await;
        }
    }

    async fn begin_empty(&self, namespace: &Namespace, broken: &Broken) {
        let _turn = self.answering().await;
        let open = namespace.broken();
        if open.is_none_or(|open| open.found_ms != broken.found_ms) {
            // The person was quicker.
            return;
        }
        let why = &broken.detail;
        tracing::warn!(%why, "a database is given up without a question and begins empty");
        let begun = namespace.recover(broken.found_ms, Request::StartEmpty);
        if let Err(error) = self.setting_aside(begun).await {
            tracing::warn!(%error, "the database did not begin empty");
        }
    }

    /// Only the store knows whether the log was still missing when it opened the database, or
    /// still a foreign one.
    async fn go_on_without_the_log(&self, namespace: &Namespace, broken: &Broken) {
        let (why, last_write_ms) = (&broken.detail, broken.last_write_ms);
        let gone_on = async {
            let _turn = self.answering().await;
            namespace.go_on_without_log(broken.found_ms).await
        };
        match self.setting_aside(gone_on).await {
            Ok(()) if self.file().is_some_and(|file| file.without_log) => {
                tracing::warn!(%why, last_write_ms, "a database goes on without its last changes");
            }
            Ok(()) if broken.problem == store::Problem::ForeignLog => {
                tracing::warn!(%why, "a database goes on without a log that is not its own");
            }
            Ok(()) => tracing::info!("the log of a database is back, and nothing is lost"),
            // Its own one is missing as well. That is the next question.
            Err(NotDone::StillBroken(next))
                if only_the_log(&next) && next.problem != broken.problem => {}
            // The store would have begun an empty one by itself, but somebody has answered. If
            // the disk may be to blame, this waits like any other question.
            Err(NotDone::StillBroken(next)) if next.problem == store::Problem::Damaged => {
                if kept_until(&next, self.replaced_ms()).is_none() {
                    self.begin_empty(namespace, &next).await;
                }
            }
            Err(error) => {
                tracing::warn!(%why, %error, "the database does not go on without its log");
                tokio::time::sleep(ANSWER_AGAIN).await;
            }
        }
    }

    /// Finish what is queued and close the database.
    pub(crate) async fn shutdown(&self, limit: Duration) {
        if let Some(store) = self.store.clone()
            && !store.shutdown(limit).await
        {
            tracing::warn!("the database was not closed in time");
        }
    }
}

/// [`shown_until`], if that is not over.
fn kept_until(broken: &Broken, replaced: Option<i64>) -> Option<i64> {
    let now = i64::try_from(crate::history::now_milliseconds()).unwrap_or(i64::MAX);
    shown_until(broken, replaced).filter(|until| *until > now)
}

/// Until when something in a history that cannot be opened may still be shown: for as long as the
/// energy is kept after the last write. Nobody can read whether there is
/// any. The last write is when the file or its log was changed last, as the file system has it. If that
/// clock was wrong and the time has not come yet, it counts as the time of the question.
///
/// `None`: nothing is there, it is damaged, or another engine wrote it. This one will never
/// read that. But if the history was `replaced` a short time ago and is damaged again, it is
/// the disk, and one empty database would follow the other. Then it waits as well.
fn shown_until(broken: &Broken, replaced: Option<i64>) -> Option<i64> {
    let lost = match broken.problem {
        store::Problem::OtherEngine => true,
        store::Problem::Damaged => {
            replaced.is_none_or(|at_ms| at_ms < broken.found_ms - WORTHLESS_AFTER_MS)
        }
        _ => only_the_log(broken),
    };
    if lost {
        return None;
    }
    Some(broken.last_write_ms?.min(broken.found_ms) + WORTHLESS_AFTER_MS)
}

/// Nothing is known to be wrong with the database itself.
fn only_the_log(broken: &Broken) -> bool {
    matches!(
        broken.problem,
        store::Problem::MissingLog | store::Problem::ForeignLog
    )
}

fn last_recovery(file: &FileHealth) -> Option<Recovery> {
    let record = file.last_recovery.clone()?;
    let text = |path: &PathBuf| path.to_string_lossy().into_owned();
    let mut reason = record.reason;
    if record.deleted && reason.ends_with(GOING_BACK) {
        reason.truncate(reason.len() - GOING_BACK.len());
    }
    Some(Recovery {
        at_ms: record.at_ms,
        reason,
        restored_from_ms: record.restored_from_ms,
        last_write_ms: record.last_write_ms,
        kept: if record.deleted {
            Vec::new()
        } else {
            record.moved_aside.iter().map(text).collect()
        },
    })
}

/// What there is to say of a database that is in use: nothing, as a rule.
fn remarks(file: &FileHealth) -> String {
    let lost = file.without_log.then(|| LAST_CHANGES_LOST.to_owned());
    let deleted = file.deleted_log.then(|| DELETED_LOG.to_owned());
    lost.into_iter()
        .chain(deleted)
        .chain(file.foreign_logs.iter().map(remark))
        .collect::<Vec<_>>()
        .join("; ")
}

fn remark(log: &SetAsideLog) -> String {
    let (path, until) = (log.path.display(), day(log.until_ms));
    format!("{FOREIGN_LOG}; it is kept as {path} until {until} (UTC) and then deleted")
}

/// The day of a time in Unix milliseconds, in the calendar that everybody uses.
fn day(at_ms: i64) -> String {
    // Years that begin in March, so that the day that is not in every year is their last.
    let days = at_ms.div_euclid(24 * 60 * 60 * 1000) + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    format!("{:04}-{month:02}-{day:02}", era * 400 + year + next)
}

/// Whether it is only being opened, or checked and then opened: nothing to tell anybody
/// about.
pub(crate) fn comes_soon(error: &Unavailable) -> bool {
    matches!(
        error.why,
        Why::Waiting(Waiting::Opening | Waiting::Reopening | Waiting::Recovery) | Why::Fenced
    )
}

/// Why there is no database now, for a person to read.
pub(crate) fn reason(error: &Unavailable) -> String {
    match error.why {
        Why::Waiting(Waiting::Opening) if error.detail.is_empty() => {
            "the database is being opened".into()
        }
        why if error.detail.is_empty() => format!("the database is not in use: {why:?}"),
        _ => error.detail.clone(),
    }
}

fn ask(broken: &Broken) -> Question {
    Question {
        id: broken.found_ms,
        problem: match broken.problem {
            store::Problem::Missing => Problem::Missing,
            store::Problem::Damaged => Problem::Damaged,
            // A person does the same about both, and `detail` says which it is.
            store::Problem::Unclear | store::Problem::ForeignLog => Problem::Unclear,
            store::Problem::MissingLog => Problem::MissingLog,
            store::Problem::OtherEngine => Problem::OtherEngine,
        },
        detail: broken.detail.clone(),
        last_write_ms: broken.last_write_ms,
        snapshot_ms: broken.snapshot_ms,
        bad_snapshots: broken.bad_snapshots.try_into().unwrap_or(u32::MAX),
        deletes: broken.deletes,
        choices: broken.choices().into_iter().filter_map(offer).collect(),
    }
}

/// As it goes over the socket. The preferences are never offered the last one.
fn offer(request: Request) -> Option<Choice> {
    match request {
        Request::RestoreSnapshot => Some(Choice::RestoreSnapshot),
        Request::StartEmpty => Some(Choice::StartEmpty),
        Request::TryAgain => Some(Choice::TryAgain),
        Request::DeleteAndStartEmpty => None,
    }
}

#[cfg(test)]
mod tests {
    use super::day;

    #[test]
    fn a_time_is_told_as_its_day() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        for (at_ms, told) in [
            (0, "1970-01-01"),
            (-1, "1969-12-31"),
            (951_782_400_000 - 1, "2000-02-28"),
            (951_782_400_000, "2000-02-29"),
            (951_782_400_000 + DAY, "2000-03-01"),
            (1_798_761_599_999, "2026-12-31"),
            (1_798_761_600_000, "2027-01-01"),
            (4_107_542_400_000, "2100-03-01"),
        ] {
            assert_eq!(day(at_ms), told);
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) use store::testing::{Fault, Faults};

    /// A database in a directory of its own, that fails on demand.
    pub(crate) struct Fixture {
        pub(crate) storage: Arc<Storage>,
        pub(crate) faults: Faults,
        pub(crate) directory: Arc<tempfile::TempDir>,
    }

    const DAEMON: Answers = Answers::Daemon(EMPTY_AFTER);

    /// Long enough for an unoptimised engine on a busy computer.
    pub(crate) const LONG: Duration = Duration::from_secs(60);

    pub(crate) fn config(directory: &std::path::Path) -> StoreConfig {
        let mut config = store::testing::quick_config(directory);
        config.read_limit = LONG;
        config
    }

    impl Databases {
        /// In one directory, and each fails by itself.
        pub(crate) fn failing(
            directory: &std::path::Path,
            preferences: &Faults,
            history: &Faults,
        ) -> Self {
            let config = |faults| Some(config(directory).with_faults(faults));
            Self::apart(config(preferences), config(history))
        }
    }

    impl Storage {
        pub(crate) fn is_asked_about(&self) -> bool {
            self.namespace.as_ref().unwrap().broken().is_some()
        }

        pub(crate) fn counts(&self) -> store::Counts {
            self.store.as_ref().unwrap().health().namespaces[0].counts
        }

        pub(crate) async fn snapshot(&self) {
            let store = self.store.as_ref().unwrap();
            store.snapshot().await.result.unwrap();
        }

        pub(super) fn strike_in_its_turn(&self) {
            let mut armed = self.armed.lock().unwrap();
            match &mut *armed {
                Some((0, fault, faults)) => {
                    faults.once(*fault);
                    *armed = None;
                }
                Some((writes, ..)) => *writes -= 1,
                None => {}
            }
        }

        /// Say how long the writes since the last call took, and forget them.
        pub(crate) fn print_times(&self, what: &str) {
            let mut times = std::mem::take(&mut *self.times.lock().unwrap());
            times.sort();
            println!(
                "{what}: {} transactions, {:?} together, median {:?}, longest {:?}",
                times.len(),
                times.iter().sum::<Duration>(),
                times[times.len() / 2],
                times[times.len() - 1]
            );
        }
    }

    impl Fixture {
        /// The one of the history.
        pub(crate) async fn new() -> Self {
            Self::again(Arc::new(tempfile::tempdir().unwrap())).await
        }

        /// The one of the preferences.
        pub(crate) async fn preferences(directory: Arc<tempfile::TempDir>) -> Self {
            let fixture = Self::of(preferences(), Answers::Person, directory, Faults::default());
            fixture.ready().await;
            fixture
        }

        /// The same directory after a restart.
        pub(crate) async fn again(directory: Arc<tempfile::TempDir>) -> Self {
            let fixture = Self::with(directory, Faults::default());
            fixture.ready().await;
            fixture
        }

        pub(crate) fn with(directory: Arc<tempfile::TempDir>, faults: Faults) -> Self {
            Self::of(history(), DAEMON, directory, faults)
        }

        /// The history of a daemon that gives no file up for as long as a test runs.
        pub(crate) fn patient(directory: Arc<tempfile::TempDir>) -> Self {
            let answers = Answers::Daemon(DAY);
            Self::of(history(), answers, directory, Faults::default())
        }

        fn of(
            registration: Registration,
            answers: Answers,
            directory: Arc<tempfile::TempDir>,
            faults: Faults,
        ) -> Self {
            let config = config(directory.path()).with_faults(&faults);
            Self::configured(config, registration, answers, directory, faults)
        }

        /// The history with settings of its own.
        pub(crate) fn history(config: StoreConfig, directory: Arc<tempfile::TempDir>) -> Self {
            Self::configured(config, history(), DAEMON, directory, Faults::default())
        }

        fn configured(
            config: StoreConfig,
            registration: Registration,
            answers: Answers,
            directory: Arc<tempfile::TempDir>,
            faults: Faults,
        ) -> Self {
            Self {
                storage: Storage::start(Some(config), registration, answers),
                faults,
                directory,
            }
        }

        /// Let so many more writes succeed, and then this happen.
        pub(crate) fn strike_after(&self, writes: u32, fault: Fault) {
            *self.storage.armed.lock().unwrap() = Some((writes, fault, self.faults.clone()));
        }

        pub(crate) fn namespace(&self) -> &Namespace {
            self.storage.namespace.as_ref().unwrap()
        }

        pub(crate) async fn ready(&self) {
            self.namespace().ready_within(LONG).await.unwrap();
        }

        pub(crate) async fn sql(&self, sql: &'static str) -> Vec<Row> {
            let mut rows = self.storage.read(vec![store::sql!(sql)]).await.unwrap();
            rows.pop().unwrap()
        }

        pub(crate) async fn put(&self, sql: &'static str) {
            let ready = self.storage.ready().unwrap();
            let statements = vec![store::sql!(sql)];
            self.storage.write(&ready, statements).await.unwrap();
        }

        /// What the store has counted since it was started.
        pub(crate) fn counts(&self) -> store::Counts {
            self.storage.counts()
        }

        /// Damage the history's file, and wait until it has begun empty. Its log goes with
        /// it: the store would ask about one that belongs to another file.
        pub(crate) async fn start_empty(&self) {
            let garbage = self.directory.path().join("garbage");
            std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
            let file = self.directory.path().join("she3list.apphistory.db");
            let _ = std::fs::remove_file(self.directory.path().join("she3list.apphistory.db-wal"));
            std::fs::rename(&garbage, file).unwrap();
            let mut changes = self.storage.changes().unwrap();
            let replaced = async {
                while self.storage.state().last_recovery.is_none() || self.storage.ready().is_err()
                {
                    changes.changed().await.unwrap();
                }
            };
            tokio::time::timeout(LONG, replaced).await.unwrap();
        }

        /// For a service that has this one and not the other.
        pub(crate) fn databases(&self) -> Databases {
            let mut databases = Databases::start(None);
            if self.storage.answers == Answers::Person {
                databases.preferences = Arc::clone(&self.storage);
            } else {
                databases.history = Arc::clone(&self.storage);
            }
            databases
        }

        /// Close the database, as a restart does, and give the directory back.
        pub(crate) async fn close(self) -> Arc<tempfile::TempDir> {
            self.storage.shutdown(LONG).await;
            self.directory
        }
    }
}
