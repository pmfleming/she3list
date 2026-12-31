//! What the handles and the writer thread share: queues, states and counts.
use crate::{
    config::{Registration, StoreConfig},
    engine::Output,
    error::{ImportError, Unavailable, WriteError},
    files::Layout,
    import::{Imported, Prepared},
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
    lifecycle::{self, Event, Namespace, Refusal, State, Trouble, Waiting},
    queue::{Admission, admit, next_turn},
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
    Import {
        prepared: Box<Prepared>,
        reply: oneshot::Sender<Result<Imported, ImportError>>,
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
            Self::Import { reply, .. } => {
                let _ = reply.send(Err(error.into()));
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
    pub(crate) core: Namespace,
    pub(crate) detail: String,
    pub(crate) queue: VecDeque<Job>,
    pub(crate) bytes: u64,
    pub(crate) counts: Counts,
    /// One read at a time, so a namespace cannot take every blocking thread.
    pub(crate) reads: Arc<Semaphore>,
}

impl Slot {
    pub(crate) fn unavailable(&self) -> Unavailable {
        Unavailable::of(self.core, &self.detail)
    }
}

pub(crate) struct Inner {
    pub(crate) slots: Vec<Slot>,
    pub(crate) last_turn: usize,
    /// Set by a shutdown: finish what is queued until then.
    pub(crate) stop_by: Option<Instant>,
    pub(crate) stopped: bool,
    pub(crate) open: bool,
    pub(crate) detail: String,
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
}

impl Shared {
    pub(crate) fn new(config: StoreConfig, registrations: Vec<Registration>) -> Self {
        let mut slots: Vec<Slot> = Vec::with_capacity(registrations.len());
        for registration in registrations {
            let mut fault = registration.fault();
            if slots.iter().any(|slot| slot.registration.name == registration.name) {
                fault = Some("the namespace is registered twice".into());
            }
            let core = match &fault {
                None => lifecycle::NEW,
                Some(_) => {
                    lifecycle::apply(lifecycle::NEW, Event::Rejected(Refusal::RegistrationInvalid))
                }
            };
            slots.push(Slot {
                registration: Arc::new(registration),
                core,
                detail: fault.unwrap_or_else(|| "the database is being opened".into()),
                queue: VecDeque::new(),
                bytes: 0,
                counts: Counts::default(),
                reads: Arc::new(Semaphore::new(1)),
            });
        }
        Self {
            layout: Layout {
                directory: config.directory.clone(),
            },
            config,
            inner: Mutex::new(Inner {
                slots,
                last_turn: usize::MAX,
                stop_by: None,
                stopped: false,
                open: false,
                detail: "the database is being opened".into(),
                damage: None,
                attention: false,
                snapshot_requests: Vec::new(),
                snapshot_running: false,
            }),
            wake: Condvar::new(),
            live: Mutex::default(),
            changes: watch::Sender::new(0),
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

    fn changed(&self) {
        self.changes.send_modify(|version| *version = version.wrapping_add(1));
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
                if slot.core != before {
                    detail.clone_into(&mut slot.detail);
                }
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

    /// Queue a job, or say at once why not.
    pub(crate) fn submit(&self, index: usize, mut job: Job) -> Result<(), WriteError> {
        let mut dropped = Vec::new();
        let result = {
            let mut inner = self.inner();
            if inner.stop_by.is_some() || inner.stopped {
                return Err(Unavailable::stopped().into());
            }
            let slot = &mut inner.slots[index];
            if !lifecycle::usable(slot.core) {
                return Err(slot.unavailable().into());
            }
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
