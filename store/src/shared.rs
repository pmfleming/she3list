//! What the handles and the writer thread share: queues, states and counts.
//! There is one of these for each database file that the process uses.
use crate::{
    choice::{Broken, NotDone},
    config::{Registration, StoreConfig},
    engine::Output,
    error::{Unavailable, WriteError},
    files::Layout,
    live::{Live, locked},
    snapshots::SnapshotRecord,
    statement::Statement,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc},
    time::Instant,
};
use store_logic::{
    directory::Files,
    lifecycle::{self, Event, Namespace, Refusal, State, Trouble, Waiting},
    queue::{Admission, admit, next_turn},
    recovery::{Answer, Copies, Request, consider},
};
use tokio::sync::{Semaphore, oneshot, watch};

/// What a committed write did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Written {
    pub rows_changed: u64,
}

/// An interactive transaction, as its caller holds it.
pub(crate) struct Begun {
    pub(crate) commands: mpsc::SyncSender<Command>,
    /// Why the writer hung up, recorded before it does.
    pub(crate) ended: Arc<OnceLock<WriteError>>,
}

/// One step of an interactive transaction.
pub(crate) enum Command {
    Run(Statement, oneshot::Sender<Result<Output, WriteError>>),
    Commit(oneshot::Sender<Result<Written, WriteError>>),
    Rollback(oneshot::Sender<Result<(), WriteError>>),
}

pub(crate) enum Work {
    Batch {
        statements: Vec<Statement>,
        reply: Option<oneshot::Sender<Result<Written, WriteError>>>,
    },
    Transaction {
        granted: oneshot::Sender<Result<Begun, WriteError>>,
    },
}

impl Work {
    /// Tell the caller that it will not happen.
    pub(crate) fn refuse(self, error: WriteError) {
        // A caller that has gone away does not need the answer.
        match self {
            Self::Batch { reply, .. } => {
                if let Some(reply) = reply {
                    let _ = reply.send(Err(error));
                }
            }
            Self::Transaction { granted } => {
                let _ = granted.send(Err(error));
            }
        }
    }
}

pub(crate) struct Job {
    pub(crate) work: Work,
    pub(crate) bytes: u64,
}

/// Counts since the process started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub committed: u64,
    /// Lost to a full queue, or queued when the database went away.
    pub dropped: u64,
    /// Turned away by a full queue.
    pub refused: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub uncertain: u64,
}

pub(crate) struct Slot {
    pub(crate) registration: Arc<Registration>,
    /// What is wrong with the registration itself.
    pub(crate) fault: Option<String>,
    pub(crate) core: Namespace,
    pub(crate) detail: String,
    pub(crate) queue: VecDeque<Job>,
    pub(crate) bytes: u64,
    pub(crate) counts: Counts,
    /// How often it has become usable, each time with a database that may be
    /// another one.
    pub(crate) openings: u64,
    /// Handles from earlier openings are refused. A quick reopening does not
    /// change that: queued work survives it as well.
    pub(crate) handles_from: u64,
    /// One read at a time, so a namespace cannot take every blocking thread.
    pub(crate) reads: Arc<Semaphore>,
}

impl Slot {
    pub(crate) fn unavailable(&self) -> Unavailable {
        Unavailable::of(self.core, &self.detail)
    }

    /// After this event, the next opening may show another database, or the write
    /// of an unknown outcome in it. A quick reopening alone is no such thing.
    fn note_loss(&mut self, event: Event) {
        let lost = match self.core.state {
            State::Fenced | State::Disabled(_) => true,
            State::Waiting(_) => {
                matches!(event, Event::FileClosed(reason) if reason != Waiting::Reopening)
            }
            State::Ok | State::Degraded(_) => false,
        };
        if lost {
            self.handles_from = self.openings + 1;
        }
    }

    /// Whether a handle from this opening may still be used. If the database has
    /// been gone since then, it may be another one now, and whoever has the handle
    /// knows nothing of it.
    pub(crate) fn usable(&self, opening: u64) -> Result<(), Unavailable> {
        if !lifecycle::usable(self.core) {
            return Err(self.unavailable());
        }
        if opening < self.handles_from {
            return Err(Unavailable {
                why: crate::Why::Waiting(Waiting::Reopening),
                detail: "the database was opened again after this handle was given out, and may \
                         be another one; call `ready()` again and read everything anew"
                    .into(),
            });
        }
        Ok(())
    }
}

/// A request about a database that cannot be opened, until it is settled.
pub(crate) struct Asked {
    pub(crate) request: Request,
    /// `Namespace::go_on_without_log`.
    without_log: bool,
    /// The writer has begun to carry it out. One that comes while the writer
    /// looks at the database without it has its turn after that.
    pub(crate) taken: bool,
    since: Instant,
    /// The namespace through which it came.
    pub(crate) index: usize,
    reply: oneshot::Sender<Result<(), NotDone>>,
}

pub(crate) struct Inner {
    pub(crate) slots: Vec<Slot>,
    pub(crate) last_turn: usize,
    /// Set by a shutdown: finish what is queued until then.
    pub(crate) stop_by: Option<Instant>,
    pub(crate) stopped: bool,
    pub(crate) open: bool,
    pub(crate) detail: String,
    /// What waits for a person's choice.
    pub(crate) broken: Option<Broken>,
    /// What that person has asked for.
    pub(crate) asked: Option<Asked>,
    /// The database that is open, or was last, was opened without its log.
    pub(crate) without_log: bool,
    /// `FileHealth::deleted_log`.
    pub(crate) deleted_log: bool,
    /// Damage met outside the writer thread.
    pub(crate) damage: Option<String>,
    /// Something other than a job wants the writer's attention.
    pub(crate) attention: bool,
    pub(crate) snapshot_requests: Vec<oneshot::Sender<SnapshotRecord>>,
    pub(crate) snapshot_running: bool,
}

pub(crate) enum Next {
    Job(usize, Job),
    Tick,
    Damage(String),
    Stop,
}

pub(crate) struct Shared {
    pub(crate) config: StoreConfig,
    pub(crate) layout: Layout,
    inner: Mutex<Inner>,
    wake: Condvar,
    live: Mutex<Option<Arc<Live>>>,
    /// Bumped at every change of state, for those who wait for one.
    pub(crate) changes: watch::Sender<u64>,
    /// How often old rows were looked for. Nobody but a test needs to know.
    #[cfg(test)]
    pub(crate) sweeps: std::sync::atomic::AtomicU32,
}

/// The files that this process uses, and which of its namespaces are in each.
pub(crate) fn divide(config: &StoreConfig, registrations: Vec<Registration>) -> Vec<Arc<Shared>> {
    let mut names = Vec::with_capacity(registrations.len());
    let mut checked = Vec::with_capacity(registrations.len());
    for registration in registrations {
        let fault = if names.contains(&registration.name) {
            Some("the namespace is registered twice".into())
        } else {
            registration.fault(config.files)
        };
        names.push(registration.name);
        checked.push((registration, fault));
    }
    let share = |only, namespaces| Arc::new(Shared::new(config.clone(), only, namespaces));
    match config.files {
        Files::Shared => vec![share(None, checked)],
        Files::PerNamespace => checked
            .into_iter()
            .map(|namespace| share(Some(namespace.0.name), vec![namespace]))
            .collect(),
    }
}

impl Shared {
    fn new(
        config: StoreConfig,
        only: Option<&'static str>,
        registrations: Vec<(Registration, Option<String>)>,
    ) -> Self {
        let mut slots: Vec<Slot> = Vec::with_capacity(registrations.len());
        for (registration, fault) in registrations {
            let core = match &fault {
                None => lifecycle::NEW,
                Some(_) => lifecycle::apply(
                    lifecycle::NEW,
                    Event::Rejected(Refusal::RegistrationInvalid),
                ),
            };
            slots.push(Slot {
                registration: Arc::new(registration),
                core,
                detail: fault
                    .clone()
                    .unwrap_or_else(|| "the database is being opened".into()),
                fault,
                queue: VecDeque::new(),
                bytes: 0,
                counts: Counts::default(),
                openings: 0,
                handles_from: 0,
                reads: Arc::new(Semaphore::new(1)),
            });
        }
        let own = slots.first().filter(|_| only.is_some());
        let own = own.map(|slot| Arc::clone(&slot.registration));
        Self {
            layout: Layout {
                directory: config.directory.clone(),
                only,
                copies: own.as_ref().map_or(Copies::Snapshots, |own| own.copies),
                with_contents: own.is_some_and(|own| own.contents),
            },
            config,
            inner: Mutex::new(Inner {
                slots,
                last_turn: usize::MAX,
                stop_by: None,
                stopped: false,
                open: false,
                detail: "the database is being opened".into(),
                broken: None,
                asked: None,
                without_log: false,
                deleted_log: false,
                damage: None,
                attention: false,
                snapshot_requests: Vec::new(),
                snapshot_running: false,
            }),
            wake: Condvar::new(),
            live: Mutex::default(),
            changes: watch::Sender::new(0),
            #[cfg(test)]
            sweeps: std::sync::atomic::AtomicU32::new(0),
        }
    }

    pub(crate) fn inner(&self) -> MutexGuard<'_, Inner> {
        locked(&self.inner)
    }

    pub(crate) fn live(&self) -> Option<Arc<Live>> {
        locked(&self.live).clone()
    }

    pub(crate) fn set_live(&self, live: Option<Arc<Live>>) -> Option<Arc<Live>> {
        std::mem::replace(&mut *locked(&self.live), live)
    }

    pub(crate) fn changed(&self) {
        self.changes
            .send_modify(|version| *version = version.wrapping_add(1));
    }

    /// Change `Inner`, then wake the writer.
    pub(crate) fn attend(&self, change: impl FnOnce(&mut Inner)) {
        {
            let mut inner = self.inner();
            change(&mut inner);
            inner.attention = true;
        }
        self.wake.notify_all();
        self.changed();
    }

    pub(crate) fn stopping(&self) -> bool {
        self.inner().stop_by.is_some()
    }

    /// Apply an event to one namespace. Every change of state comes through
    /// here or through `file_closed`.
    pub(crate) fn event(&self, index: usize, event: Event, detail: &str) {
        let changed = {
            let mut inner = self.inner();
            let slot = &mut inner.slots[index];
            let before = slot.core;
            slot.core = lifecycle::apply(before, event);
            match event {
                Event::Committed { .. } => slot.counts.committed += 1,
                Event::Trouble(Trouble::TransactionsTimeOut) => slot.counts.timed_out += 1,
                Event::Trouble(Trouble::FileBusy | Trouble::WritesFail) => slot.counts.failed += 1,
                Event::UncertainWrite => slot.counts.uncertain += 1,
                _ => {}
            }
            slot.openings += u64::from(!lifecycle::usable(before) && lifecycle::usable(slot.core));
            slot.note_loss(event);
            let changed = slot.core != before;
            if changed {
                slot.detail = detail.to_owned();
                let name = slot.registration.name;
                if lifecycle::usable(slot.core) {
                    tracing::info!(namespace = name, state = ?slot.core.state, detail, "store namespace");
                } else {
                    tracing::warn!(namespace = name, state = ?slot.core.state, detail, "store namespace");
                }
            }
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// The file is closed. Queued work survives a quick reopening; when the
    /// database is gone for longer, the callers are told.
    pub(crate) fn file_closed(&self, reason: Waiting, detail: &str) {
        let mut refused = Vec::new();
        {
            let mut inner = self.inner();
            inner.open = false;
            detail.clone_into(&mut inner.detail);
            for slot in &mut inner.slots {
                let before = slot.core;
                slot.core = lifecycle::apply(before, Event::FileClosed(reason));
                if slot.core != before || matches!(slot.core.state, State::Waiting(_)) {
                    detail.clone_into(&mut slot.detail);
                }
                slot.note_loss(Event::FileClosed(reason));
                if reason != Waiting::Reopening || slot.core.state == State::Fenced {
                    slot.bytes = 0;
                    slot.counts.dropped += slot.queue.len() as u64;
                    let error = slot.unavailable();
                    refused.extend(slot.queue.drain(..).map(|job| (job, error.clone())));
                }
            }
        }
        for (job, error) in refused {
            job.work.refuse(error.into());
        }
        self.changed();
    }

    /// Take a person's answer to the question that `about` names, or say at once
    /// why not. The receiver hears how it ended.
    pub(crate) fn ask(
        &self,
        index: usize,
        about: i64,
        request: Request,
        without_log: bool,
    ) -> Result<oneshot::Receiver<Result<(), NotDone>>, NotDone> {
        let (reply, answer) = oneshot::channel();
        {
            let mut inner = self.inner();
            if inner.stop_by.is_some() || inner.stopped {
                return Err(Unavailable::stopped().into());
            }
            let open = inner.broken.as_ref().map(|broken| broken.found_ms);
            let snapshot = inner
                .broken
                .as_ref()
                .is_some_and(|broken| broken.snapshot_ms.is_some());
            let (copies, busy) = (self.layout.copies, inner.asked.is_some());
            match consider(open, about, snapshot, copies, busy, request) {
                Answer::Accept => {
                    inner.asked = Some(Asked {
                        request,
                        without_log,
                        taken: false,
                        since: Instant::now(),
                        index,
                        reply,
                    });
                }
                Answer::NotBroken if !inner.open => {
                    return Err(inner.slots[index].unavailable().into());
                }
                Answer::NotBroken => return Err(NotDone::NotBroken),
                Answer::Outdated => return Err(NotDone::Outdated),
                Answer::AlreadyAsked => return Err(NotDone::AlreadyAsked),
                Answer::NoSnapshot => return Err(NotDone::NoSnapshot),
                Answer::NotOffered => return Err(NotDone::NotOffered),
            }
        }
        self.wake.notify_all();
        Ok(answer)
    }

    /// What the writer is to do now, if somebody has asked for something, and whether
    /// without the log.
    pub(crate) fn take_up(&self) -> Option<(Request, bool)> {
        let mut inner = self.inner();
        let asked = inner.asked.as_mut()?;
        asked.taken = true;
        Some((asked.request, asked.without_log))
    }

    /// The database cannot be opened, and this is the question now. Whoever has
    /// asked for what was just tried hears `failed`. A request that nobody has
    /// begun with stays, unless it was the answer to another question.
    pub(crate) fn put_question(&self, broken: Broken, failed: impl FnOnce(Request) -> NotDone) {
        let detail = broken.to_string();
        let mut inner = self.inner();
        let open = inner.broken.as_ref().map(|open| open.found_ms);
        let same = open == Some(broken.found_ms);
        let ended = inner.asked.take_if(|asked| asked.taken || !same);
        inner.broken = Some(broken);
        drop(inner);
        self.file_closed(Waiting::Choice, &detail);
        if let Some(asked) = ended {
            let _ = asked.reply.send(Err(if asked.taken {
                failed(asked.request)
            } else {
                NotDone::Outdated
            }));
        }
    }

    /// Whether a request that came through this namespace is not settled yet.
    pub(crate) fn asked_through(&self, index: usize) -> bool {
        let inner = self.inner();
        inner
            .asked
            .as_ref()
            .is_some_and(|asked| asked.index == index)
    }

    /// Tell whoever has asked for something how it ended.
    pub(crate) fn settle(&self, result: Result<(), NotDone>) {
        let asked = self.inner().asked.take();
        if let Some(asked) = asked {
            // Whoever asked may have stopped waiting for the answer.
            let _ = asked.reply.send(result);
        }
    }

    /// Whoever has asked for something has waited for others for as long as an
    /// opening does.
    pub(crate) fn overdue(&self) -> bool {
        let inner = self.inner();
        let asked = inner.asked.as_ref();
        asked.is_some_and(|asked| asked.since.elapsed() > self.config.open_wait)
    }

    /// Wait until a person has chosen, `changed` says that the file is not the
    /// same any more, or `until`. It is looked at every `poll`.
    pub(crate) fn await_choice(&self, until: Option<Instant>, changed: impl Fn() -> bool) {
        let mut inner = self.inner();
        while inner.stop_by.is_none() && inner.asked.is_none() {
            let left = until.map(|until| until.saturating_duration_since(Instant::now()));
            if left.is_some_and(|left| left.is_zero()) {
                return;
            }
            let poll = self.config.poll;
            let (woken, waited) = self
                .wake
                .wait_timeout(inner, left.map_or(poll, |left| left.min(poll)))
                .unwrap_or_else(PoisonError::into_inner);
            inner = woken;
            if waited.timed_out() && changed() {
                return;
            }
        }
    }

    /// Queue a job, or say at once why not.
    pub(crate) fn submit(
        &self,
        index: usize,
        opening: u64,
        mut job: Job,
    ) -> Result<(), WriteError> {
        let mut dropped = Vec::new();
        let result = {
            let mut inner = self.inner();
            if inner.stop_by.is_some() || inner.stopped {
                return Err(Unavailable::stopped().into());
            }
            let slot = &mut inner.slots[index];
            slot.usable(opening)?;
            let registration = Arc::clone(&slot.registration);
            // An empty job still occupies memory.
            job.bytes = job.bytes.max(64);
            loop {
                match admit(
                    registration.overflow,
                    registration.queue,
                    slot.queue.len(),
                    slot.bytes,
                    job.bytes,
                ) {
                    Admission::Accept => {
                        slot.bytes += job.bytes;
                        slot.queue.push_back(job);
                        break Ok(());
                    }
                    Admission::DropOldest => {
                        if let Some(oldest) = slot.queue.pop_front() {
                            slot.bytes = slot.bytes.saturating_sub(oldest.bytes);
                            slot.counts.dropped += 1;
                            dropped.push(oldest);
                        }
                        let event = Event::Trouble(Trouble::DroppingWrites);
                        slot.core = lifecycle::apply(slot.core, event);
                        "the queue overflows".clone_into(&mut slot.detail);
                    }
                    Admission::RefuseFull => {
                        slot.counts.refused += 1;
                        let event = Event::Trouble(Trouble::RefusingWrites);
                        slot.core = lifecycle::apply(slot.core, event);
                        "the queue is full".clone_into(&mut slot.detail);
                        break Err(WriteError::QueueFull);
                    }
                    Admission::RefuseTooLarge => {
                        slot.counts.refused += 1;
                        break Err(WriteError::TooLarge);
                    }
                }
            }
        };
        for job in dropped {
            job.work.refuse(WriteError::Dropped);
        }
        self.wake.notify_all();
        result
    }

    /// Put a job back that could not begin. It keeps its place; whatever came
    /// after it may still push it out.
    pub(crate) fn requeue(&self, index: usize, job: Job) {
        let mut inner = self.inner();
        let slot = &mut inner.slots[index];
        slot.bytes += job.bytes;
        slot.queue.push_front(job);
    }

    /// The next thing for the writer to do, waiting until `until` for it.
    pub(crate) fn next(&self, until: Instant) -> Next {
        let mut inner = self.inner();
        loop {
            if let Some(damage) = inner.damage.take() {
                return Next::Damage(damage);
            }
            if std::mem::take(&mut inner.attention) || Instant::now() >= until {
                return Next::Tick;
            }
            if inner.stop_by.is_some_and(|by| Instant::now() >= by) {
                return Next::Stop;
            }
            let has_work: Vec<bool> = inner
                .slots
                .iter()
                .map(|slot| lifecycle::usable(slot.core) && !slot.queue.is_empty())
                .collect();
            if let Some(index) = next_turn(&has_work, inner.last_turn) {
                inner.last_turn = index;
                let slot = &mut inner.slots[index];
                if let Some(job) = slot.queue.pop_front() {
                    slot.bytes = slot.bytes.saturating_sub(job.bytes);
                    return Next::Job(index, job);
                }
            }
            if inner.stop_by.is_some() {
                return Next::Stop;
            }
            let wait = until.saturating_duration_since(Instant::now());
            inner = self
                .wake
                .wait_timeout(inner, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Pause between two attempts to open; a shutdown ends it.
    pub(crate) fn pause(&self, until: Instant) {
        let mut inner = self.inner();
        while inner.stop_by.is_none() && Instant::now() < until {
            let wait = until.saturating_duration_since(Instant::now());
            inner = self
                .wake
                .wait_timeout(inner, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}
