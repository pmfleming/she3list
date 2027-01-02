//! The one thread per process and file that writes. It also opens, prepares,
//! sweeps and closes, so nothing else in the process ever has to coordinate with
//! it.
//!
//! No code of a service runs here. A batch is data, and an interactive
//! transaction sends its statements one by one, so a service that hangs loses
//! its transaction and nothing else.
use crate::{
    choice::{Broken, NotDone},
    config::{Registration, TableLimit},
    engine::{self, Connection, Output},
    error::{EngineError, Unavailable, Why, WriteError},
    faults::{Fault, Faults},
    files::{self, Beside, Identity, Lock, Mark},
    guard::{self, Allowed},
    live::Live,
    namespaces::{self, NotPrepared},
    session::{self, Finding, Wish},
    shared::{Begun, Command, Job, Next, Shared, Work, Written},
    snapshots::{self, SnapshotRecord},
    turns,
    written::LogNote,
};
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, OnceLock, mpsc},
    time::{Duration, Instant},
};
use store_logic::{
    commit::{Settled, Step, settle},
    lifecycle::{self, Event, Refusal, State, Trouble, Waiting},
    log::{Emptying, emptying},
    queue::{AfterBusy, after_busy},
    recovery::{Copies, Diagnosis, Request, Suspicion, deletes, must_leave, suspect},
    retention,
};
use tokio::sync::oneshot;

/// How many false alarms this process may raise before it gives up its store.
const FALSE_ALARMS: u32 = 3;
/// Rows deleted by one sweep, at least.
const SWEEP_ROWS: u64 = 2000;
/// How long the first attempt to get a namespace's file waits for its owner. A
/// process that was just killed is gone in a moment.
const DYING: Duration = Duration::from_secs(1);
/// How often the pause between two attempts to open an unclear file doubles.
/// Each of them reads the whole file.
const DOUBLINGS: u32 = 5;
/// The longest time between two looks for logs that were set aside.
const EXPIRY: Duration = Duration::from_secs(60 * 60);

/// What is said of a file that is no longer the one that was opened.
const REPLACED: &str = "the database file was deleted or replaced";
/// The same of the files that the engine keeps open beside it.
const LOG_REPLACED: &str = "the log of the database was deleted or replaced";

/// Why the open database must be closed.
enum Leave {
    Stop,
    /// An outcome is unknown, or the engine lost its footing.
    Reopen(String),
    /// Damage was met or reported.
    Recover(String),
}

impl Leave {
    /// What the namespaces are told meanwhile.
    fn explained(&self) -> (Waiting, &str) {
        match self {
            Self::Stop => (Waiting::Unavailable, "the store was shut down"),
            Self::Reopen(detail) => (Waiting::Reopening, detail),
            Self::Recover(detail) => (Waiting::Recovery, detail),
        }
    }
}

/// How a transaction ended.
enum End {
    Committed,
    /// `BEGIN` failed: nothing was attempted.
    NotBegun(EngineError),
    RolledBack(WriteError),
    Uncertain(String),
}

struct Ended<T> {
    end: End,
    /// What the body returned, if it got that far.
    value: Option<T>,
    leave: Option<Leave>,
}

/// A body that must be rolled back, and whether the file is suspect.
struct Undo {
    error: WriteError,
    damage: Option<String>,
}

impl From<EngineError> for Undo {
    fn from(error: EngineError) -> Self {
        let damage = error.alarm();
        Self {
            error: error.into(),
            damage,
        }
    }
}

impl From<WriteError> for Undo {
    fn from(error: WriteError) -> Self {
        Self {
            error,
            damage: None,
        }
    }
}

struct Upkeep {
    ownership: Option<Lock>,
    changed_since_sweep: u64,
    last_change: u64,
    last_sweep_ms: Option<i64>,
    /// More rows are due for deletion now.
    pending: bool,
}

/// What the snapshots of a database that cannot be opened are worth. Finding out
/// reads them completely, so it is remembered for as long as they do not change.
#[derive(Default)]
struct Offer {
    seen: Vec<(PathBuf, Option<Mark>)>,
    snapshot_ms: Option<i64>,
    bad_snapshots: usize,
}

/// The question that is open.
struct Question {
    /// The file that it is about, if there is one, and how that looked.
    file: Option<Mark>,
    /// What exactly is wrong with it.
    diagnosis: Diagnosis,
    broken: Broken,
}

pub(crate) struct Writer {
    shared: Arc<Shared>,
    upkeep: Vec<Upkeep>,
    question: Option<Question>,
    offer: Option<Offer>,
    /// The latest name that a question had. No two have the same.
    asked_ms: i64,
    /// Attempts to open an unclear file since somebody asked for one.
    tries: u32,
    /// The file this process last called damaged, and how often that turned
    /// out to be wrong.
    suspected: Option<Identity>,
    /// The file that this process had open last.
    last: Option<Identity>,
    /// What the engine has open beside it.
    beside: Beside,
    /// How the database looked when the log was emptied last. In a file of its own
    /// nothing else changes it.
    emptied: Option<Mark>,
    /// Where the same is written down, and how the log ends.
    note: Option<LogNote>,
    false_alarms: u32,
    /// When to look for logs that were set aside and whose time is over.
    next_expiry: Cell<Instant>,
    /// From when on a clock that is behind is taken for right. The computer may have been started
    /// just now, and the network corrects its clock in the first minutes.
    clock_settles: Instant,
    /// To find out whether the clock was behind until now.
    clock: RefCell<files::Clock>,
    /// How long to wait for the owner's lock of a file of its own.
    patience: Duration,
    /// The store has deleted the log of another database since it opened this one last.
    deleted_log: Cell<bool>,
}

impl Writer {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        let upkeep = shared
            .inner()
            .slots
            .iter()
            .map(|_| Upkeep {
                ownership: None,
                changed_since_sweep: 0,
                last_change: 0,
                last_sweep_ms: None,
                pending: false,
            })
            .collect();
        Self {
            shared,
            upkeep,
            question: None,
            offer: None,
            asked_ms: 0,
            tries: 0,
            suspected: None,
            last: None,
            beside: Beside::default(),
            emptied: None,
            note: None,
            false_alarms: 0,
            next_expiry: Cell::new(Instant::now()),
            clock_settles: Instant::now() + EXPIRY,
            clock: RefCell::default(),
            patience: DYING,
            deleted_log: Cell::new(false),
        }
    }

    pub(crate) fn run(mut self) {
        let config = self.shared.config.clone();
        loop {
            if self.shared.stopping() {
                break;
            }
            let ran = catch_unwind(AssertUnwindSafe(|| self.session()));
            let (pause, waiting, detail) = match ran.unwrap_or_else(|_| self.collapse()) {
                Ok(Leave::Stop) => break,
                Ok(leave) => {
                    let (waiting, detail) = leave.explained();
                    // Others need a moment to see the marker as well.
                    let pause = match waiting {
                        Waiting::Recovery => Duration::from_millis(50),
                        _ => Duration::ZERO,
                    };
                    (pause, waiting, detail.to_owned())
                }
                Err(mut failure) => {
                    if let Some(finding) = failure.finding.take() {
                        let Err(error) = self.note_question(finding.mark) else {
                            self.await_choice(&finding, failure.detail);
                            continue;
                        };
                        failure.waiting = Waiting::Unavailable;
                        failure.detail.push_str(
                            "; nobody is asked what to do yet, because that cannot be written \
                             down: ",
                        );
                        failure.detail.push_str(&error.to_string());
                    }
                    (config.retry, failure.waiting, failure.detail)
                }
            };
            tracing::warn!(?waiting, detail, "the database is closed");
            self.shared.file_closed(waiting, &detail);
            self.keep_or_refuse(waiting, detail);
            self.shared.pause(Instant::now() + pause);
        }
        let detail = "the store was shut down";
        self.shared.file_closed(Waiting::Unavailable, detail);
        self.keep_or_refuse(Waiting::Unavailable, detail.into());
        // Let go of the namespaces before anyone hears that this has ended.
        self.upkeep.clear();
        self.shared.attend(|inner| inner.stopped = true);
    }

    /// The database is closed, and not because of a question. Others may be in
    /// the way for a moment: then the question stays, and so does what somebody
    /// has chosen, to be tried again, unless he has waited for too long. For any
    /// other reason no choice helps, so there is no question, and whoever has
    /// answered it hears why. The two never part: a choice without its question
    /// would not be carried out, and nobody would hear of it.
    fn keep_or_refuse(&mut self, waiting: Waiting, detail: String) {
        let why = Unavailable {
            why: Why::Waiting(waiting),
            detail,
        };
        match waiting {
            Waiting::Recovery | Waiting::Opening | Waiting::Reopening => {
                if self.shared.overdue() {
                    self.shared.settle(Err(why.into()));
                }
            }
            Waiting::Choice
            | Waiting::OwnedElsewhere
            | Waiting::OtherEngine
            | Waiting::Unavailable => {
                self.question = None;
                // First, so that nobody can answer it any more.
                self.shared.inner().broken = None;
                self.shared.settle(Err(why.into()));
            }
        }
    }

    /// Nobody is asked before that is on disk. Otherwise the next start, which
    /// may come before the answer, would know nothing of the question, and
    /// replace the database if that is what was laid down. If the question is
    /// open already, it stays.
    fn note_question(&self, about: Option<Mark>) -> Result<(), EngineError> {
        let shared = &self.shared;
        let faults = &shared.config.faults;
        let noted = faults.fail(Fault::Question);
        let noted = noted.and_then(|()| Ok(session::note_question(&shared.layout, about)?));
        match noted {
            Err(error) if self.question.is_some() => {
                tracing::error!(%error, "a restart may replace the database without an answer");
                Ok(())
            }
            noted => noted,
        }
    }

    /// The database cannot be opened. Say why and what can be done, and go on
    /// without it until somebody has chosen, the file has changed or, if that
    /// may help, some time has passed.
    fn await_choice(&mut self, finding: &Finding, detail: String) {
        let shared = Arc::clone(&self.shared);
        if shared.inner().asked.is_some() {
            // It may have failed because of a snapshot.
            self.offer = None;
        }
        let (snapshot_ms, bad_snapshots) = self.look_at_snapshots();
        let file = finding.mark;
        let same = self.question.take().filter(|open| {
            open.file == file
                && open.diagnosis == finding.diagnosis
                && open.broken.snapshot_ms == snapshot_ms
        });
        if same.is_none() {
            self.asked_ms = files::now_ms().max(self.asked_ms + 1);
        }
        let broken = Broken {
            found_ms: self.asked_ms,
            problem: session::problem(finding.diagnosis),
            detail,
            last_write_ms: finding.last_write_ms,
            snapshot_ms,
            bad_snapshots,
            deletes: deletes(shared.layout.copies, None),
            copies: shared.layout.copies,
        };
        if same.is_none_or(|open| open.broken != broken) {
            tracing::error!(?broken, "the database waits for a choice");
        }
        self.question = Some(Question {
            file,
            diagnosis: finding.diagnosis,
            broken: broken.clone(),
        });
        shared.put_question(broken.clone(), |request| {
            if request == Request::RestoreSnapshot && snapshot_ms.is_none() {
                NotDone::NoSnapshot
            } else {
                NotDone::StillBroken(broken)
            }
        });
        let until = finding.passing.then(|| {
            let pause = shared.config.retry * 2_u32.pow(self.tries.min(DOUBLINGS));
            Instant::now() + pause
        });
        self.tries = self.tries.saturating_add(1);
        let main = shared.layout.main();
        shared.await_choice(until, || {
            self.expire();
            Mark::of(&main) != finding.mark
        });
        let tried_again =
            shared.inner().asked.as_ref().map(|asked| asked.request) == Some(Request::TryAgain);
        if tried_again || Mark::of(&main) != finding.mark {
            (self.tries, self.false_alarms) = (0, 0);
        }
    }

    /// Delete the logs that were set aside and whose time is over: at the start, and then
    /// when that of the next one is, whether the database is open or a question about it.
    fn expire(&self) {
        let (now, clock) = (Instant::now(), files::now_ms());
        if self.shared.config.faults.strikes(Fault::ClockCorrected) {
            self.clock
                .borrow_mut()
                .was_behind(Duration::from_secs(24 * 60 * 60));
        }
        // Not at the next look: the process may have ended by then, and the one after it does
        // not know by which clock a log has its name.
        let corrected = self.clock.borrow().is_corrected(clock, files::up_ms());
        if now < self.next_expiry.get() && !corrected {
            return;
        }
        let layout = &self.shared.layout;
        let settled = now >= self.clock_settles;
        // First, because a log that has too old a time in its name would be deleted now.
        let corrected = (self.clock.borrow_mut()).correct(layout, clock, files::up_ms());
        let found = corrected.and_then(|corrected| {
            let (changed, next) = files::expire_foreign_logs(layout, clock, settled)?;
            Ok((corrected || changed, next))
        });
        let (changed, next) = found.unwrap_or_else(|error| {
            tracing::warn!(%error, "the logs that were set aside cannot be looked at");
            (false, None)
        });
        if changed {
            // Who shows where they lie looks again.
            self.shared.changed();
        }
        let left = next.map_or(EXPIRY, |until| {
            Duration::from_millis(u64::try_from(until - clock).unwrap_or_default())
        });
        self.next_expiry.set(now + left.min(EXPIRY));
    }

    /// When the newest good snapshot was taken, and how many are no use.
    fn look_at_snapshots(&mut self) -> (Option<i64>, usize) {
        let layout = &self.shared.layout;
        let seen: Vec<_> = snapshots::list(layout)
            .unwrap_or_default()
            .into_iter()
            .map(|found| {
                let mark = Mark::of(&found.path);
                (found.path, mark)
            })
            .collect();
        let known = self.offer.take().filter(|offer| offer.seen == seen);
        let offer = known.unwrap_or_else(|| match session::pick(layout) {
            Ok(picked) => Offer {
                seen,
                snapshot_ms: picked.good.map(|good| good.taken_ms),
                bad_snapshots: picked.bad,
            },
            Err(error) => {
                tracing::error!(%error, "the snapshots cannot be read");
                Offer::default()
            }
        });
        let answer = (offer.snapshot_ms, offer.bad_snapshots);
        self.offer = Some(offer);
        answer
    }

    /// The writer panicked. The connection is gone, and with it whatever was
    /// not committed; the namespace being served cannot know which it was.
    fn collapse(&self) -> Result<Leave, session::NotOpened> {
        tracing::error!("the store's writer panicked");
        if let Some(live) = self.shared.set_live(None) {
            live.close();
            let index = self.shared.inner().last_turn;
            if index < self.upkeep.len() {
                self.shared
                    .event(index, Event::UncertainWrite, "the writer failed");
            }
        }
        Err(session::NotOpened::new(
            Waiting::Unavailable,
            "the writer failed and is starting again",
        ))
    }

    /// Become the only process that opens this namespace's file. The lock stays
    /// until the writer ends, also while the file is closed and opened again.
    fn own_file(&mut self, name: &str) -> Result<(), session::NotOpened> {
        let fault = self.shared.inner().slots[0].fault.clone();
        if let Some(fault) = fault {
            // Its name is in the name of every file, so nothing is touched.
            let event = Event::Rejected(Refusal::RegistrationInvalid);
            self.shared.event(0, event, &fault);
            return Err(session::NotOpened::new(Waiting::Unavailable, fault));
        }
        session::enter(&self.shared.config, &self.shared.layout)?;
        let path = self.shared.layout.ownership(name);
        let ownership = &mut self.upkeep[0].ownership;
        if ownership.as_ref().is_some_and(|lock| lock.is_at(&path)) {
            return Ok(());
        }
        *ownership = None;
        let patience = std::mem::take(&mut self.patience);
        let shared = &self.shared;
        match Lock::exclusive_within(&path, patience, || shared.stopping())? {
            Some(lock) => {
                lock.sign()?;
                *ownership = Some(lock);
                Ok(())
            }
            None => {
                let owner = std::fs::read_to_string(&path).unwrap_or_default();
                Err(session::NotOpened::new(
                    Waiting::OwnedElsewhere,
                    format!(
                        "another process (number {owner}) writes this namespace and has {} to \
                         itself; waiting until it ends",
                        shared.layout.main().display()
                    ),
                ))
            }
        }
    }

    /// From opening the database to closing it.
    fn session(&mut self) -> Result<Leave, session::NotOpened> {
        let shared = Arc::clone(&self.shared);
        let config = &shared.config;
        // Of a file of its own, nobody else can say whether it is sound. One that
        // all processes share may well serve the others, so nobody is asked.
        let distrusted = suspect(self.false_alarms, FALSE_ALARMS) == Suspicion::GiveUp;
        if distrusted && shared.layout.only.is_none() {
            return Err(session::NotOpened::new(
                Waiting::Unavailable,
                session::DISTRUSTED,
            ));
        }
        match shared.layout.only {
            None => session::enter(config, &shared.layout)?,
            Some(name) => self.own_file(name)?,
        }
        self.expire();
        // Without a question, the file was opened for him, and closed again
        // before his namespace could be used. Whatever is wrong with it now, he
        // has seen nothing of it. To look again is still what he wants.
        let asked = self.question.is_some();
        let (request, without_log) = shared.take_up().unzip();
        let deleted_log = || {
            self.deleted_log.set(true);
            shared.inner().deleted_log = true;
            shared.changed();
        };
        let wish = Wish {
            request: request.filter(|request| asked || *request == Request::TryAgain),
            without_log: without_log == Some(true),
            about: self.question.as_ref().and_then(|question| question.file),
            answers: self.question.as_ref().map(|question| question.diagnosis),
            asked,
            distrusted,
            deleted_log: &deleted_log,
        };
        let opened = session::open(config, &shared.layout, wish, || shared.stopping());
        if opened.as_ref().is_err_and(|refused| refused.alarmed) {
            // Nobody raises an alarm before the last one has been dealt with.
            let file = Identity::of(&shared.layout.main()).ok();
            self.false_alarms = if file.is_some() && file == self.suspected {
                self.false_alarms + 1
            } else {
                0
            };
            self.suspected = file;
        }
        let mut opened = opened?;
        (self.question, self.offer, self.tries) = (None, None, 0);
        if distrusted {
            // It is another file now.
            self.false_alarms = 0;
        }
        // The same file again means the check found nothing wrong with it.
        if let Some(suspected) = self.suspected.take() {
            self.false_alarms = if suspected == opened.file {
                self.false_alarms + 1
            } else {
                0
            };
        }
        // However short the file was closed: what a service remembers, and what
        // it has queued, was about the one before.
        let before = self.last.replace(opened.file);
        let another = before.is_some_and(|before| before != opened.file);
        {
            let mut inner = shared.inner();
            inner.without_log = opened.without_log || (inner.without_log && !another);
            inner.deleted_log = self.deleted_log.take() || (inner.deleted_log && !another);
        }
        if another {
            let detail = "another file has taken the place of the database";
            shared.file_closed(Waiting::Opening, detail);
        }
        let connection = {
            let stopping = || shared.stopping();
            let _reading = turns::reading(&shared.layout, config.busy_wait, stopping)?;
            let connection = opened.connections.pop().ok_or_else(|| {
                EngineError::Other("the database was opened without connections".into())
            })?;
            // Several namespaces in one file have this connection together.
            let largest = shared
                .inner()
                .slots
                .iter()
                .map(|slot| slot.registration.write_cache_kib)
                .max();
            let cache_kib = largest.unwrap_or(config.read_cache_kib);
            engine::configure_writer(&connection, config.busy_wait, cache_kib)?;
            connection
        };
        let file = opened.file;
        (self.beside, self.emptied) = (opened.beside, Mark::of(&shared.layout.main()));
        self.note = opened.note.take();
        let live = Live::new(opened, config.clone(), shared.layout.clone(), || {
            shared.stopping()
        })?;
        #[cfg(test)]
        let _ = live.writer.set(connection.clone());
        let live = Arc::new(live);
        shared.set_live(Some(Arc::clone(&live)));
        shared.attend(|inner| {
            inner.open = true;
            inner.broken = None;
            inner.damage = None;
            inner.detail.clear();
        });
        let leave = self.serve(&connection, &live);
        self.announce(Some(&leave));
        shared.set_live(None);
        live.stop();
        let gone = self.replaced() == Some(LOG_REPLACED);
        if gone || matches!(leave, Leave::Stop) {
            self.leave_no_log(&connection, gone);
        }
        drop(connection);
        live.close();
        if let Leave::Recover(reason) = &leave {
            // `serve` leaves for a marker of others as well.
            if !session::marked(&shared.layout) {
                // Without its log a sound file is no false alarm.
                self.suspected = (!gone).then_some(file);
                session::raise_marker(&shared.layout, reason)?;
            }
        }
        Ok(leave)
    }

    /// Put what is only in the log into the database, and write down that it is there.
    /// If the database is another file, its last writes stay in the log, and the next
    /// start asks about that. If it was written over when its log had gone, nothing of
    /// that log is put over what is there now.
    fn leave_no_log(&self, connection: &Connection, gone: bool) {
        let layout = &self.shared.layout;
        let (Some(file), main) = (self.last, Mark::of(&layout.main())) else {
            return;
        };
        if main.is_none_or(|main| main.identity != file) || (gone && main != self.emptied) {
            return;
        }
        let note = self.note.as_ref();
        let done = turns::leave_no_log(connection, layout, note, gone).and_then(|emptied| {
            if emptied {
                session::note_emptied(layout, file)?;
            }
            Ok(emptied)
        });
        match done {
            Ok(saved) if gone => tracing::warn!(saved, "{LOG_REPLACED}"),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the log stays beside the database"),
        }
    }

    /// Say that the database will be closed: before it is, so that nobody who is
    /// told that a namespace is ready finds it gone, and before the caller whose
    /// write failed hears of it, so that he can wait for the next one.
    fn announce(&self, leave: Option<&Leave>) {
        if let Some(leave) = leave {
            let (waiting, detail) = leave.explained();
            self.shared.file_closed(waiting, detail);
        }
    }

    fn serve(&mut self, connection: &Connection, live: &Arc<Live>) -> Leave {
        let mut next_tick = Instant::now();
        loop {
            let until = if self.upkeep.iter().any(|slot| slot.pending) {
                Instant::now()
            } else {
                next_tick
            };
            let leave = match self.shared.next(until) {
                Next::Stop => Some(Leave::Stop),
                Next::Damage(reason) => Some(Leave::Recover(reason)),
                Next::Job(index, job) => self
                    .perform(connection, index, job)
                    .or_else(|| self.tidy(connection)),
                Next::Tick => {
                    let leave = self.tick(connection, live);
                    next_tick = Instant::now() + self.shared.config.poll;
                    leave
                }
            };
            if let Some(leave) = leave {
                return leave;
            }
        }
    }

    /// Empty the log when it is time to.
    fn tidy(&mut self, connection: &Connection) -> Option<Leave> {
        let emptied = turns::tidy(
            connection,
            &self.shared.layout,
            self.note.as_ref(),
            self.shared.config.busy_wait,
        );
        if emptied == Ok(true) {
            self.emptied = Mark::of(&self.shared.layout.main());
        }
        Self::maintained(emptied.map(drop))
    }

    fn maintained(done: Result<(), EngineError>) -> Option<Leave> {
        match done {
            Ok(()) | Err(EngineError::Busy) => None,
            Err(error) => Some(match error.alarm() {
                Some(reason) => Leave::Recover(reason),
                None => Leave::Reopen(format!("the log could not be emptied: {error}")),
            }),
        }
    }

    fn registration(&self, index: usize) -> (Arc<Registration>, store_logic::lifecycle::Namespace) {
        let inner = self.shared.inner();
        let slot = &inner.slots[index];
        (Arc::clone(&slot.registration), slot.core)
    }

    /// Whether the name of the database, or that of its log, leads to another file than
    /// the one that is open, or to none. Whatever is written then is lost with the open
    /// one.
    fn replaced(&self) -> Option<&'static str> {
        let layout = &self.shared.layout;
        if Identity::of(&layout.main()).ok() != self.last {
            return Some(REPLACED);
        }
        (layout.beside_open() != self.beside).then_some(LOG_REPLACED)
    }

    /// Everything that is not a write.
    fn tick(&mut self, connection: &Connection, live: &Arc<Live>) -> Option<Leave> {
        let replaced = self.replaced();
        if must_leave(session::marked(&self.shared.layout), replaced.is_some()) {
            let reason = replaced.unwrap_or("a check was asked for");
            return Some(Leave::Recover(reason.into()));
        }
        if emptying(files::length(&self.shared.layout.log())) == Emptying::CloseEverywhere {
            let reason = "the log has grown too long";
            // Raised here, so that a sound file does not count as a false alarm.
            return Some(match session::raise_marker(&self.shared.layout, reason) {
                Ok(()) => Leave::Recover(reason.into()),
                Err(error) => Leave::Reopen(error.to_string()),
            });
        }
        self.expire();
        let limit = self.shared.config.busy_wait;
        let relieved = turns::relieve(connection, &self.shared.layout, limit);
        if let Some(leave) = Self::maintained(relieved) {
            return Some(leave);
        }
        let owned = self.upkeep.first().and_then(|own| own.ownership.as_ref());
        if let (Some(name), Some(lock)) = (self.shared.layout.only, owned)
            && !lock.is_at(&self.shared.layout.ownership(name))
        {
            let reason = "the owner's lock file was deleted or replaced";
            return Some(Leave::Reopen(reason.into()));
        }
        for index in 0..self.upkeep.len() {
            let (registration, core) = self.registration(index);
            // Whoever has answered a question about the file wants his namespace
            // back, also one that was disabled or fenced before.
            let asked = self.shared.asked_through(index);
            if (asked || lifecycle::wants_preparing(core))
                && let Some(leave) = self.prepare(connection, index, &registration, asked)
            {
                return Some(leave);
            }
            let (_, core) = self.registration(index);
            if lifecycle::usable(core)
                && let Some(leave) = self.sweep(connection, index, &registration)
            {
                return Some(leave);
            }
        }
        self.start_snapshot(live);
        self.tidy(connection)
    }

    /// Make a namespace usable, or say why it is not. With `asked`, somebody
    /// waits to hear that, and only once it is settled is he told and is the
    /// namespace brought back: a request that fails brings nothing back.
    fn prepare(
        &mut self,
        connection: &Connection,
        index: usize,
        registration: &Registration,
        asked: bool,
    ) -> Option<Leave> {
        let shared = Arc::clone(&self.shared);
        let failed = |waiting: Waiting, detail: String| {
            let why = Why::Waiting(waiting);
            shared.settle(Err(Unavailable { why, detail }.into()));
        };
        // A fenced namespace stays fenced, but whoever has asked hears why.
        let rejected = |refusal: Refusal, detail: String| {
            shared.event(index, Event::Rejected(refusal), &detail);
            if asked {
                let why = Why::Disabled(refusal);
                shared.settle(Err(Unavailable { why, detail }.into()));
            }
        };
        let fault = shared.inner().slots[index].fault.clone();
        if let Some(fault) = fault {
            rejected(Refusal::RegistrationInvalid, fault);
            return None;
        }
        if self.upkeep[index].ownership.is_none() {
            match Lock::exclusive(&shared.layout.ownership(registration.name)) {
                Ok(Some(lock)) => self.upkeep[index].ownership = Some(lock),
                Ok(None) => {
                    let detail = "another process writes this namespace";
                    shared.event(index, Event::OwnershipRefused, detail);
                    if asked {
                        failed(Waiting::OwnedElsewhere, detail.into());
                    }
                    return None;
                }
                Err(error) => {
                    let detail = error.to_string();
                    shared.event(index, Event::FileClosed(Waiting::Unavailable), &detail);
                    if asked && shared.overdue() {
                        failed(Waiting::Unavailable, detail);
                    }
                    return None;
                }
            }
        }
        shared.event(
            index,
            Event::OwnershipTaken,
            "the namespace is being prepared",
        );
        let deadline = Instant::now() + shared.config.migration_limit;
        let faults = &shared.config.faults;
        let prepared = faults
            .fail(Fault::PrepareBusy)
            .and_then(|()| faults.fail(Fault::PrepareErrs))
            .map_err(NotPrepared::Later)
            .and_then(|()| {
                namespaces::prepare(
                    connection,
                    registration,
                    (&shared.layout, self.note.as_ref(), shared.config.busy_wait),
                    deadline,
                )
            });
        match prepared {
            Ok(()) => {
                if asked {
                    let because = "the service asked for a recovery";
                    shared.event(index, Event::ReopenRequested, because);
                    shared.event(index, Event::OwnershipTaken, because);
                }
                shared.event(index, Event::Prepared, "");
                if asked {
                    shared.settle(Ok(()));
                }
            }
            Err(NotPrepared::Rejected(refusal, detail)) => rejected(refusal, detail),
            Err(NotPrepared::Later(error)) => {
                if let Some(reason) = error.alarm() {
                    return Some(Leave::Recover(reason));
                }
                // Still waiting; the next tick tries again. A transaction that
                // could not be closed needs a new connection.
                let detail = error.to_string();
                shared.event(index, Event::FileClosed(Waiting::Unavailable), &detail);
                if asked && shared.overdue() {
                    failed(Waiting::Unavailable, detail.clone());
                }
                if engine::in_transaction(connection) || error != EngineError::Busy {
                    return Some(Leave::Reopen(detail));
                }
            }
        }
        None
    }

    fn perform(&mut self, connection: &Connection, index: usize, job: Job) -> Option<Leave> {
        let (registration, _) = self.registration(index);
        let faults = &self.shared.config.faults;
        let leave = match job.work {
            Work::Batch { statements, reply } => {
                let mut changed = 0;
                let limit = registration.transaction_limit;
                let ended = self.transact(connection, limit, faults, |deadline| {
                    for statement in &statements {
                        self.shared.config.faults.fail(Fault::Damage)?;
                        changed += engine::run(
                            connection,
                            &statement.sql,
                            &statement.values,
                            Some(deadline),
                        )?
                        .changed;
                    }
                    self.close_body(connection, &registration, changed)
                });
                if matches!(&ended.end, End::NotBegun(EngineError::Busy))
                    && after_busy(registration.overflow, reply.is_none()) == AfterBusy::KeepQueued
                {
                    let work = Work::Batch { statements, reply };
                    self.shared.requeue(
                        index,
                        Job {
                            work,
                            bytes: job.bytes,
                        },
                    );
                    let event = Event::Trouble(Trouble::FileBusy);
                    self.shared
                        .event(index, event, "another process holds the file");
                    return None;
                }
                let result = self.settled(index, &ended.end, changed);
                self.announce(ended.leave.as_ref());
                if let Some(reply) = reply {
                    let _ = reply.send(result.map(|()| Written {
                        rows_changed: changed,
                    }));
                }
                ended.leave
            }
            Work::Transaction { granted } => {
                self.interact(connection, index, &registration, granted)
            }
        };
        if leave.is_none() && self.upkeep[index].changed_since_sweep > 0 {
            return self.sweep(connection, index, &registration);
        }
        leave
    }

    /// The last checks inside a transaction, just before `COMMIT`.
    fn close_body(
        &self,
        connection: &Connection,
        registration: &Registration,
        changed: u64,
    ) -> Result<(), Undo> {
        if changed > 0 {
            namespaces::check_caps(connection, registration)?;
        }
        self.shared.config.faults.fail(Fault::Write)?;
        Ok(())
    }

    /// Run one transaction from `BEGIN` to its settled end. `faults` are those
    /// that may strike it.
    ///
    /// The file and its log are compared with those that were opened, twice. Before
    /// `COMMIT`, because then it is still certain that nothing is stored. And after
    /// it, because only that makes "stored" true: the change is in the log then, and
    /// whatever takes the place of a file later takes the place of one that had it.
    ///
    /// Then it is written down how the log ends, before anybody hears that the change is
    /// stored (`written`).
    fn transact<T>(
        &self,
        connection: &Connection,
        limit: Duration,
        faults: &Faults,
        body: impl FnOnce(Instant) -> Result<T, Undo>,
    ) -> Ended<T> {
        // The wait for other processes is bounded by the busy timeout. The
        // time limit starts once the lock is ours.
        let turn = match turns::begin(
            connection,
            &self.shared.layout,
            self.shared.config.busy_wait,
        ) {
            Ok(turn) => turn,
            Err(error) => {
                let leave = match error.alarm() {
                    Some(reason) => Some(Leave::Recover(reason)),
                    None if error == EngineError::Busy => None,
                    None => Some(Leave::Reopen(error.to_string())),
                };
                return Ended {
                    end: End::NotBegun(error),
                    value: None,
                    leave,
                };
            }
        };
        let (value, mut undo) = match body(Instant::now() + limit) {
            Ok(value) => (Some(value), None),
            Err(undo) => (None, Some(undo)),
        };
        let (mut commit, mut rollback) = (Step::NotTried, Step::NotTried);
        let mut detail = String::new();
        let mut step = |result: Result<Output, EngineError>| match result {
            Ok(_) => Step::Succeeded,
            Err(error) => {
                detail = error.to_string();
                Step::Failed
            }
        };
        assert!(!faults.strikes(Fault::Panic), "injected fault: Panic");
        let mut replaced = undo.as_ref().map_or_else(|| self.replaced(), |_| None);
        let note = self.note.as_ref();
        if let (None, None, Some(note)) = (&undo, replaced, note)
            && let Err(error) = note.begins()
        {
            undo = Some(EngineError::from(error).into());
        }
        let mut in_place = true;
        if undo.is_none() && replaced.is_none() {
            let main = self.shared.layout.main();
            if let Err(error) = faults.replace(Fault::ReplaceWhileCommitting, &main) {
                tracing::error!(%error, "the other file could not be put there");
            }
            if faults.strikes(Fault::DeleteLogWhileCommitting) {
                let _ = files::remove(&self.shared.layout.log());
            }
            commit = step(if faults.strikes(Fault::CommitLost) {
                Err(EngineError::Other("injected fault: CommitLost".into()))
            } else {
                engine::run(connection, "COMMIT", &[], None)
                    .and_then(|output| faults.fail(Fault::CommitUnheard).map(|()| output))
            });
            // An older note says less about the log and nothing that is wrong.
            if commit == Step::Succeeded
                && let Some(Err(error)) = note.map(|note| note.ends(connection))
            {
                tracing::warn!(%error, "it is not written down how the log ends");
            }
            replaced = self.replaced();
            in_place = replaced.is_none();
        } else if engine::in_transaction(connection) {
            rollback = step(
                faults
                    .fail(Fault::Rollback)
                    .and_then(|()| engine::run(connection, "ROLLBACK", &[], None)),
            );
        } else {
            // The engine has already rolled back, and no COMMIT was sent.
            rollback = Step::Succeeded;
        }
        // What the engine has made of it is known, whatever became of the file.
        let ended = commit == Step::Succeeded || rollback == Step::Succeeded;
        // After an alarm nobody knows what the engine left in the shared index.
        // Then the note stays, and the next writer cleans up.
        let alarmed = undo.as_ref().is_some_and(|undo| undo.damage.is_some());
        if ended && !alarmed {
            turn.finish();
        }
        match (settle(commit, rollback, in_place), replaced) {
            (Settled::Committed, _) => {
                // A log that others may read is not worth keeping open.
                match self.shared.layout.protect() {
                    Ok(()) => Ended {
                        end: End::Committed,
                        value,
                        leave: None,
                    },
                    Err(error) => Ended {
                        end: End::Committed,
                        value,
                        leave: Some(Leave::Reopen(error.to_string())),
                    },
                }
            }
            (Settled::RolledBack, Some(replaced)) => Ended {
                // What everybody hears who asks when the file is closed.
                end: End::RolledBack(WriteError::Unavailable(Unavailable {
                    why: Why::Waiting(Waiting::Recovery),
                    detail: replaced.into(),
                })),
                value,
                leave: Some(Leave::Recover(replaced.into())),
            },
            (Settled::RolledBack, None) => {
                let undo = undo.unwrap_or_else(|| WriteError::Failed("rolled back".into()).into());
                Ended {
                    end: End::RolledBack(undo.error),
                    value: None,
                    leave: undo.damage.map(Leave::Recover),
                }
            }
            (Settled::Uncertain, Some(replaced)) if commit == Step::Succeeded => Ended {
                end: End::Uncertain(format!("{replaced} while it was being stored")),
                value,
                leave: Some(Leave::Recover(replaced.into())),
            },
            (Settled::Uncertain, _) => Ended {
                end: End::Uncertain(detail.clone()),
                value,
                leave: Some(Leave::Reopen(format!(
                    "a write had an unknown outcome: {detail}"
                ))),
            },
        }
    }

    /// Record how a transaction ended and say it to the caller.
    fn settled(&mut self, index: usize, end: &End, changed: u64) -> Result<(), WriteError> {
        let shared = &self.shared;
        let trouble = |error: &WriteError| match error {
            WriteError::TimedOut => Trouble::TransactionsTimeOut,
            WriteError::FileBusy => Trouble::FileBusy,
            _ => Trouble::WritesFail,
        };
        match end {
            End::Committed => {
                let upkeep = &mut self.upkeep[index];
                upkeep.changed_since_sweep = upkeep.changed_since_sweep.saturating_add(changed);
                upkeep.last_change = changed;
                let drained = shared.inner().slots[index].queue.is_empty();
                shared.event(index, Event::Committed { drained }, "");
                Ok(())
            }
            End::NotBegun(error) => {
                let error = WriteError::from(error.clone());
                shared.event(index, Event::Trouble(trouble(&error)), &error.to_string());
                Err(error)
            }
            End::RolledBack(error) => {
                shared.event(index, Event::Trouble(trouble(error)), &error.to_string());
                Err(error.clone())
            }
            End::Uncertain(detail) => {
                shared.event(index, Event::UncertainWrite, detail);
                Err(WriteError::Uncertain(detail.clone()))
            }
        }
    }

    /// Serve one interactive transaction until it ends or its time is up.
    fn interact(
        &mut self,
        connection: &Connection,
        index: usize,
        registration: &Registration,
        granted: oneshot::Sender<Result<Begun, WriteError>>,
    ) -> Option<Leave> {
        if granted.is_closed() {
            return None;
        }
        let mut granted = Some(granted);
        let mut changed = 0;
        let (mut abandoned, mut unclaimed) = (false, false);
        let mut rolled_back = None;
        let mut converse = |receive: &mpsc::Receiver<Command>, deadline: Instant| {
            let mut bytes = 0_u64;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let (statement, reply) = match receive.recv_timeout(left) {
                    Ok(Command::Run(statement, reply)) => (statement, reply),
                    Ok(Command::Commit(reply)) => {
                        return match self.close_body(connection, registration, changed) {
                            Ok(()) => Ok(reply),
                            Err(undo) => {
                                let _ = reply.send(Err(undo.error.clone()));
                                Err(undo)
                            }
                        };
                    }
                    Ok(Command::Rollback(reply)) => {
                        abandoned = true;
                        rolled_back = Some(reply);
                        return Err(WriteError::Failed("rolled back by the caller".into()).into());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => return Err(WriteError::TimedOut.into()),
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        abandoned = true;
                        return Err(WriteError::Failed("the caller went away".into()).into());
                    }
                };
                bytes = bytes.saturating_add(statement.bytes());
                let result = if bytes > registration.max_transaction_bytes {
                    Err(Undo::from(WriteError::TooLarge))
                } else if let Err(reason) =
                    guard::check(&statement.sql, registration.name, Allowed::Write)
                {
                    Err(WriteError::NotAllowed(reason).into())
                } else {
                    self.shared
                        .config
                        .faults
                        .fail(Fault::Damage)
                        .and_then(|()| {
                            engine::run(
                                connection,
                                &statement.sql,
                                &statement.values,
                                Some(deadline),
                            )
                        })
                        .map_err(Undo::from)
                };
                match result {
                    Ok(output) => {
                        changed += output.changed;
                        let _ = reply.send(Ok(output));
                    }
                    Err(undo) => {
                        let _ = reply.send(Err(undo.error.clone()));
                        // A refused statement leaves the transaction usable.
                        // Late, damaged or oversized ones end it.
                        let ends = undo.damage.is_some()
                            || matches!(undo.error, WriteError::TimedOut | WriteError::TooLarge)
                            || !engine::in_transaction(connection);
                        if ends {
                            return Err(undo);
                        }
                    }
                }
            }
        };
        let limit = registration.transaction_limit;
        let faults = &self.shared.config.faults;
        let ended = self.transact(connection, limit, faults, |deadline| {
            let (commands, receive) = mpsc::sync_channel(1);
            let reason = Arc::new(OnceLock::new());
            let begun = Begun {
                commands,
                ended: Arc::clone(&reason),
            };
            if let Some(granted) = granted.take()
                && granted.send(Ok(begun)).is_err()
            {
                unclaimed = true;
                return Err(WriteError::Failed("the caller went away".into()).into());
            }
            let result = converse(&receive, deadline);
            if let Err(undo) = &result {
                let _ = reason.set(undo.error.clone());
            }
            drop(receive);
            result
        });
        let result = if (abandoned || unclaimed) && matches!(ended.end, End::RolledBack(_)) {
            // The caller's own choice is not a failure of the store.
            Ok(())
        } else {
            self.settled(index, &ended.end, changed)
        };
        self.announce(ended.leave.as_ref());
        if let Some(granted) = granted {
            let error = result.clone().err().unwrap_or(WriteError::FileBusy);
            let _ = granted.send(Err(error));
        }
        if let Some(reply) = rolled_back {
            let _ = reply.send(result.clone());
        }
        if let Some(reply) = ended.value {
            let _ = reply.send(result.map(|()| Written {
                rows_changed: changed,
            }));
        }
        ended.leave
    }

    /// Delete surplus rows if it is time to, in a transaction of its own, so
    /// that no service's write can fail because of old rows.
    fn sweep(
        &mut self,
        connection: &Connection,
        index: usize,
        registration: &Registration,
    ) -> Option<Leave> {
        let now = files::now_ms();
        let interval =
            i64::try_from(self.shared.config.sweep_interval.as_millis()).unwrap_or(i64::MAX);
        // Without a table that loses its old rows there is nothing to do.
        let smallest = registration.limits.iter().filter_map(TableLimit::kept);
        let smallest = smallest.min()?;
        let upkeep = &mut self.upkeep[index];
        let due = store_logic::due(upkeep.last_sweep_ms, now, interval);
        let slack = retention::slack(smallest);
        if !upkeep.pending && !retention::sweep_now(upkeep.changed_since_sweep, slack, due) {
            return None;
        }
        #[cfg(test)]
        self.shared
            .sweeps
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Always more than the last write brought in, so a sweep catches up.
        let most = SWEEP_ROWS.max(upkeep.last_change.saturating_mul(2));
        // A fault that a test arms is meant for a service's write. This can run
        // at any moment, also for another namespace, and would use it up.
        let (limit, faults) = (registration.transaction_limit, Faults::default());
        let ended = self.transact(connection, limit, &faults, |deadline| {
            Ok(namespaces::sweep(connection, registration, most, deadline)?)
        });
        let upkeep = &mut self.upkeep[index];
        match ended.end {
            End::Committed => {
                upkeep.pending = ended.value == Some(true);
                upkeep.changed_since_sweep = 0;
                upkeep.last_sweep_ms = Some(now);
            }
            End::NotBegun(_) | End::RolledBack(_) | End::Uncertain(_) => {
                // Deleting old rows twice does no harm, so nothing is fenced.
                // Try again at the next tick, not at once.
                upkeep.pending = false;
                upkeep.last_sweep_ms = None;
                if let End::RolledBack(error) = ended.end {
                    let event = Event::Trouble(Trouble::WritesFail);
                    self.shared
                        .event(index, event, &format!("deleting old rows: {error}"));
                }
            }
        }
        ended.leave
    }

    /// Start a snapshot beside the writer if one is due or was asked for.
    fn start_snapshot(&self, live: &Arc<Live>) {
        if self.shared.layout.copies != Copies::Snapshots {
            return;
        }
        let config = &self.shared.config;
        let interval = config
            .snapshot_interval
            .map(|interval| i64::try_from(interval.as_millis()).unwrap_or(i64::MAX));
        let mut inner = self.shared.inner();
        inner
            .snapshot_requests
            .retain(|request| !request.is_closed());
        let asked = !inner.snapshot_requests.is_empty();
        if inner.snapshot_running || inner.stop_by.is_some() {
            return;
        }
        if !asked {
            // A failed attempt is repeated sooner, but not at every tick.
            let due = interval.is_some_and(|interval| {
                let now = files::now_ms();
                let attempted = snapshots::last(&self.shared.layout).map(|last| last.attempted_ms);
                store_logic::due(snapshots::newest_ms(&self.shared.layout), now, interval)
                    && store_logic::due(attempted, now, interval.min(600_000))
            });
            // An empty database is not worth a snapshot.
            let used = inner.slots.iter().any(|slot| slot.core.state == State::Ok);
            if !due || !used {
                return;
            }
        }
        inner.snapshot_running = true;
        let requests = std::mem::take(&mut inner.snapshot_requests);
        drop(inner);
        let (shared, live) = (Arc::clone(&self.shared), Arc::clone(live));
        let only_if_due = if asked { None } else { interval };
        let work = move || {
            let take = AssertUnwindSafe(|| take_snapshot(&shared, live, only_if_due, requests));
            if catch_unwind(take).is_err() {
                tracing::error!("taking a snapshot panicked");
            }
            shared.attend(|inner| inner.snapshot_running = false);
        };
        let started = std::thread::Builder::new()
            .name("store-snapshot".into())
            .spawn(work);
        if let Err(error) = started {
            tracing::error!(%error, "no thread for the snapshot");
            self.shared.inner().snapshot_running = false;
        }
    }
}

fn take_snapshot(
    shared: &Shared,
    live: Arc<Live>,
    only_if_due: Option<i64>,
    requests: Vec<oneshot::Sender<SnapshotRecord>>,
) {
    let config = &shared.config;
    let deadline = Instant::now() + config.open_wait;
    let taken = loop {
        let taken = live.with_connection(|connection| {
            snapshots::take(
                &shared.layout,
                connection,
                config.snapshots_kept,
                only_if_due,
                || live.is_closing(),
                &config.faults,
            )
        });
        if live.is_closing() && !matches!(taken, Ok(Some(_))) {
            // The file will be opened again. Whoever asked can wait for that.
            drop(live);
            shared.attend(|inner| inner.snapshot_requests.extend(requests));
            return;
        }
        match taken {
            // Another process is at it. Whoever asked wants one from now.
            Ok(None) if !requests.is_empty() && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            other => break other,
        }
    };
    drop(live);
    let failed = |error: String| SnapshotRecord {
        attempted_ms: files::now_ms(),
        result: Err(error),
    };
    let (record, damage) = match taken {
        Ok(Some(taken)) => (taken.record, taken.damaged),
        Ok(None) => (failed("another process is taking a snapshot".into()), None),
        Err(error) => (failed(error.to_string()), None),
    };
    for request in requests {
        let _ = request.send(record.clone());
    }
    if damage.is_some() {
        shared.attend(|inner| inner.damage = damage);
    }
}

#[cfg(test)]
mod tests {
    use crate::{Files, Overflow, Registration, Statement, Store, TableLimit, testing};
    use std::{
        sync::{Arc, atomic::Ordering},
        time::Duration,
    };

    /// A small table that refuses rows has none to delete, so it does not make
    /// the store look for old rows more often in the others.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_table_that_loses_rows_is_swept() {
        let keep = TableLimit::KeepNewest {
            table: "alpha__log",
            order_by: "id",
            max_rows: 1000,
            max_age: None,
        };
        let refuse = |table, max_rows| TableLimit::RefuseBeyond { table, max_rows };
        for files in [Files::PerNamespace, Files::Shared] {
            // One sweep when the namespace is ready, and none for twenty rows.
            for (limit, sweeps) in [(keep.clone(), 1), (refuse("alpha__log", 1000), 0)] {
                let root = tempfile::tempdir().expect("directory");
                let mut config = testing::quick_config(root.path());
                config.files = files;
                let own = Registration::new("alpha", "alpha", Overflow::Refuse)
                    .migration(
                        "CREATE TABLE alpha__one(id INTEGER PRIMARY KEY) STRICT;
                         CREATE TABLE alpha__log(id INTEGER PRIMARY KEY) STRICT;",
                    )
                    .limit(refuse("alpha__one", 1))
                    .limit(limit);
                let store = Store::start(config, vec![own]);
                let namespace = store.namespace("alpha");
                let ready = namespace.ready_within(Duration::from_secs(20)).await;
                let ready = ready.expect("ready");
                for _ in 0..20 {
                    let row = Statement::new("INSERT INTO alpha__log DEFAULT VALUES", vec![]);
                    ready.write(vec![row]).await.expect("written");
                }
                let shared = Arc::clone(&store.parts[0]);
                assert!(store.shutdown(Duration::from_secs(20)).await);
                let counted = shared.sweeps.load(Ordering::Relaxed);
                assert_eq!(counted, sweeps, "{files:?}");
            }
        }
    }
}
