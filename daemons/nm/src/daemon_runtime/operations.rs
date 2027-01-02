//! The work that goes on after its answer: who began it, what it tells of itself and how it
//! ends. Everything about one operation is behind one lock, so its end and a cancellation
//! have an order.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use nm_api::clock::Revision;
use nm_api::events::{
    Attempt, BandProgress, BandStep, ConnectFailed, ConnectProgress, ConnectStep, HotspotProgress,
    ScanProgress, StatisticsProgress, StatisticsStep, VpnProgress,
};
use nm_api::model::ConnectTargetIdentity;
use nm_api::refusals::Failure;
use nm_api::replies::{OperationKind, RequestStatus};
use tokio::sync::watch;

use crate::error::{DomainError, ErrorCode, ErrorOperation, ErrorReport, recover_lock};
use crate::nm::Nm;

/// How long an operation that is over can still be asked about, and how many of them.
const REMEMBERED: Duration = Duration::from_secs(300);
const MOST_REMEMBERED: usize = 256;

static REQUEST_IDS: shelllist_daemon_core::IdSequence = shelllist_daemon_core::IdSequence::new(1);

pub(crate) fn next_request_id(prefix: &str) -> String {
    REQUEST_IDS.next(prefix)
}

/// What one kind of operation tells of itself.
pub(crate) trait Progress: Send + Sync + Sized + 'static {
    const OPERATION: ErrorOperation;
    fn is_over(&self) -> bool;
    fn told(values: watch::Receiver<Self>) -> Told;
    fn of(told: &Told) -> Option<&watch::Receiver<Self>>;
}

macro_rules! progress {
    ($($kind:ident($state:ty, $operation:ident): $over:expr;)+) => {
        /// What an operation told last, and all that it will tell.
        pub(crate) enum Told { $($kind(watch::Receiver<$state>)),+ }

        impl Told {
            const fn kind(&self) -> OperationKind {
                match self { $(Self::$kind(_) => OperationKind::$kind),+ }
            }

            fn is_over(&self) -> bool {
                match self { $(Self::$kind(values) => values.borrow().is_over()),+ }
            }
        }

        $(impl Progress for $state {
            const OPERATION: ErrorOperation = ErrorOperation::$operation;

            fn is_over(&self) -> bool {
                let over: fn(&Self) -> bool = $over;
                over(self)
            }

            fn told(values: watch::Receiver<Self>) -> Told {
                Told::$kind(values)
            }

            fn of(told: &Told) -> Option<&watch::Receiver<Self>> {
                match told {
                    Told::$kind(values) => Some(values),
                    _ => None,
                }
            }
        })+
    };
}

progress! {
    Connect(ConnectProgress, Connect): |it| it.step.is_over();
    Scan(ScanProgress, Scan): |it| !matches!(it, ScanProgress::Scanning { .. });
    Band(BandProgress, BandOperation):
        |it| !matches!(it.step, BandStep::Preparing | BandStep::Applying);
    Statistics(StatisticsProgress, Statistics):
        |it| !matches!(it.step, StatisticsStep::Waiting | StatisticsStep::Sampled(_));
    // It has a passphrase, which has no copies.
    Hotspot(Arc<HotspotProgress>, HotspotOperation):
        |it| !matches!(**it, HotspotProgress::Preparing | HotspotProgress::Activating);
    Vpn(VpnProgress, VpnOperation):
        |it| !matches!(it, VpnProgress::Preparing | VpnProgress::Activating);
}

struct Entry {
    nm: Arc<Nm>,
    began: Instant,
    told: Told,
    /// `None` when its connection is gone: nobody will ask about it any more.
    owner: Option<String>,
    target_ssid: Option<Arc<[u8]>>,
    cancellation: Arc<AtomicBool>,
    timed_out: bool,
    /// Its NetworkManager has gone, and nobody had cancelled it before.
    lost: bool,
    /// When its work was over and it had let go of everything.
    ended: Option<Instant>,
}

impl Entry {
    fn is_of(&self, owner: &str) -> bool {
        self.owner.as_deref() == Some(owner)
    }

    /// Asks it to end, because what it was asked of has gone.
    fn lose(&mut self) {
        self.lost |= !self.cancellation.swap(true, Ordering::AcqRel);
    }

    fn cancel(&self) -> Cancelled {
        self.cancellation.store(true, Ordering::Release);
        Cancelled {
            nm: Arc::clone(&self.nm),
            connecting_to: match self.told {
                Told::Connect(_) => self.target_ssid.clone(),
                _ => None,
            },
        }
    }
}

/// An operation that was asked to end. It ends by itself, and may take a while.
pub(super) struct Cancelled {
    pub(super) nm: Arc<Nm>,
    /// A connect also leaves an activation behind in NetworkManager.
    pub(super) connecting_to: Option<Arc<[u8]>>,
}

#[derive(Default)]
pub(crate) struct Operations {
    table: Mutex<HashMap<String, Entry>>,
    ended: Condvar,
}

impl Operations {
    fn table(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        recover_lock(&self.table, "daemon operations")
    }

    pub(super) fn begin<S: Progress>(
        self: &Arc<Self>,
        prefix: &str,
        owner: &str,
        target_ssid: Option<Vec<u8>>,
        nm: Arc<Nm>,
        first: S,
    ) -> Operation<S> {
        let (tell, told) = watch::channel(first);
        let operation = Operation {
            id: next_request_id(prefix),
            operations: Arc::clone(self),
            cancellation: Arc::default(),
            tell,
        };
        let entry = Entry {
            nm,
            began: Instant::now(),
            told: S::told(told),
            owner: Some(owner.into()),
            target_ssid: target_ssid.map(Arc::from),
            cancellation: Arc::clone(&operation.cancellation),
            timed_out: false,
            lost: false,
            ended: None,
        };
        let mut table = self.table();
        forget_old(&mut table, Instant::now());
        table.insert(operation.id.clone(), entry);
        operation
    }

    /// What an operation of this kind tells, also when it is over. `None` is for one that
    /// `owner` did not begin.
    pub(crate) fn told<S: Progress>(&self, id: &str, owner: &str) -> Option<watch::Receiver<S>> {
        let mut table = self.table();
        forget_old(&mut table, Instant::now());
        let entry = table.get(id).filter(|entry| entry.is_of(owner))?;
        S::of(&entry.told).cloned()
    }

    pub(crate) fn status(&self, id: &str, owner: &str) -> RequestStatus {
        let mut table = self.table();
        forget_old(&mut table, Instant::now());
        let Some(entry) = table.get(id).filter(|entry| entry.is_of(owner)) else {
            return RequestStatus::Unknown;
        };
        let last = match &entry.told {
            Told::Connect(told) => Some(Box::new(told.borrow().clone())),
            _ => None,
        };
        let revision = last.as_ref().map_or(Revision::FIRST, |last| last.revision);
        if entry.told.is_over() {
            return last.map_or(RequestStatus::Unknown, |outcome| RequestStatus::Finished {
                revision,
                outcome,
            });
        }
        if entry.ended.is_some() {
            return RequestStatus::Unknown; // It broke off, and told no end.
        }
        RequestStatus::Running {
            kind: entry.told.kind(),
            elapsed_ms: crate::deadline::duration_ms(entry.began.elapsed()),
            revision,
            last,
            // One that is lost has the same flag, and nobody asked for that.
            cancellation_requested: entry.cancellation.load(Ordering::Acquire) && !entry.lost,
            timed_out: entry.timed_out,
        }
    }

    pub(super) fn is_connecting(&self, owner: &str) -> bool {
        self.table().values().any(|entry| {
            entry.is_of(owner) && entry.ended.is_none() && matches!(entry.told, Told::Connect(_))
        })
    }

    /// Asks one to end that `owner` began and that is not over.
    pub(super) fn cancel(&self, id: &str, owner: &str) -> Option<Cancelled> {
        let table = self.table();
        let entry = table.get(id).filter(|entry| entry.is_of(owner))?;
        (entry.ended.is_none() && !entry.told.is_over()).then(|| entry.cancel())
    }

    /// The connection of `owner` has ended, and with it what was begun on it.
    pub(super) fn cancel_all_of(&self, owner: &str) -> Vec<(String, Cancelled)> {
        let mut table = self.table();
        table.retain(|_, entry| !(entry.is_of(owner) && entry.ended.is_some()));
        let of_owner = table.iter_mut().filter(|(_, entry)| entry.is_of(owner));
        of_owner
            .filter_map(|(id, entry)| {
                entry.owner = None;
                (!entry.told.is_over()).then(|| (id.clone(), entry.cancel()))
            })
            .collect()
    }

    /// A connect has had its time. That asks it to end, and does not say that it has. When it
    /// was asked to end before, or has lost its NetworkManager, that was first and is told.
    pub(super) fn expire(&self, id: &str) -> Option<Cancelled> {
        let mut table = self.table();
        let entry = table.get_mut(id)?;
        if entry.ended.is_some() || entry.told.is_over() {
            return None;
        }
        entry.timed_out |= !entry.cancellation.swap(true, Ordering::AcqRel);
        Some(entry.cancel())
    }

    pub(super) fn cancel_connects_to(&self, ssid: &[u8]) -> Vec<String> {
        let table = self.table();
        let mut ids = table
            .iter()
            .filter(|(_, entry)| {
                entry.ended.is_none()
                    && matches!(entry.told, Told::Connect(_))
                    && entry.target_ssid.as_deref() == Some(ssid)
            })
            .map(|(id, entry)| {
                entry.cancel();
                id.clone()
            })
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }

    /// Ends all that began with another NetworkManager than the one that is there now.
    pub(super) fn cancel_unless_with(&self, nm_owner: Option<&str>) {
        let mut table = self.table();
        for entry in table.values_mut().filter(|entry| entry.ended.is_none()) {
            if Some(entry.nm.destination()) != nm_owner {
                entry.lose();
                entry.nm.wake_waiters();
            }
        }
    }

    pub(super) fn cancel_all(&self) {
        self.table().values().for_each(|entry| {
            entry.cancel();
        });
    }

    /// Waits until these have let go of everything, and gives those that have not.
    pub(super) fn wait_for(&self, ids: &[String], timeout: Duration) -> Vec<String> {
        let runs = |table: &HashMap<String, Entry>, id: &String| {
            table.get(id).is_some_and(|entry| entry.ended.is_none())
        };
        if ids.is_empty() {
            return Vec::new();
        }
        let (table, _) = self
            .ended
            .wait_timeout_while(self.table(), timeout, |table| {
                ids.iter().any(|id| runs(table, id))
            })
            .unwrap_or_else(PoisonError::into_inner);
        let mut pending: Vec<_> = ids.iter().filter(|id| runs(&table, id)).cloned().collect();
        pending.sort();
        pending
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.table().values().all(|entry| entry.ended.is_some())
    }

    /// As if `REMEMBERED` had passed.
    #[cfg(test)]
    pub(super) fn forget_all(&self) {
        forget_old(&mut self.table(), Instant::now() + REMEMBERED);
    }
}

fn forget_old(table: &mut HashMap<String, Entry>, now: Instant) {
    table.retain(|_, entry| {
        entry
            .ended
            .is_none_or(|ended| now.saturating_duration_since(ended) < REMEMBERED)
    });
    let mut ended: Vec<_> = table.values().filter_map(|entry| entry.ended).collect();
    if ended.len() > MOST_REMEMBERED {
        ended.sort_unstable();
        let oldest = ended[ended.len() - MOST_REMEMBERED];
        table.retain(|_, entry| entry.ended.is_none_or(|ended| ended >= oldest));
    }
}

/// An operation as its work has it. When it goes, the operation has let go of everything.
pub(crate) struct Operation<S> {
    id: String,
    operations: Arc<Operations>,
    cancellation: Arc<AtomicBool>,
    tell: watch::Sender<S>,
}

/// How the work of an operation ended.
pub(crate) enum End<T> {
    Done(T),
    /// It was done, but had been cancelled before.
    TooLate(T),
    Cancelled,
    Failed(Failure),
}

impl<S> Operation<S> {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn cancellation(&self) -> &AtomicBool {
        &self.cancellation
    }

    /// The NetworkManager that it began with has gone before its work began.
    pub(super) fn lose(&self) {
        if let Some(entry) = self.operations.table().get_mut(&self.id) {
            entry.lose();
        }
    }

    #[cfg(test)]
    pub(crate) fn shared_cancellation(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancellation)
    }
}

impl<S: Progress> Operation<S> {
    /// One that no runtime knows, and what it tells.
    #[cfg(test)]
    pub(crate) fn alone(nm: Arc<Nm>, first: S) -> (Self, watch::Receiver<S>) {
        let operations = Arc::<Operations>::default();
        let operation = operations.begin("test", "its owner", None, nm, first);
        let told = operation.tell.subscribe();
        (operation, told)
    }

    pub(crate) fn tell(&self, now: S) {
        self.tell.send_replace(now);
    }

    pub(crate) fn end<T>(&self, result: Result<T>) -> End<T> {
        let error = match result {
            Ok(result) if self.cancellation.load(Ordering::Acquire) => return End::TooLate(result),
            Ok(result) => return End::Done(result),
            Err(error) => error,
        };
        let report = ErrorReport::from_error(&error, S::OPERATION);
        if report.code == ErrorCode::Cancelled {
            tracing::info!(request_id = self.id, operation = %S::OPERATION, "operation cancelled");
            return End::Cancelled;
        }
        tracing::warn!(
            request_id = self.id,
            operation = %S::OPERATION,
            code = %report.code,
            message = %report.message,
            "operation failed"
        );
        End::Failed(report.failure())
    }
}

impl Operation<ConnectProgress> {
    /// Names the network better, for all that is told after this.
    pub(crate) fn aim(&self, target: ConnectTargetIdentity) {
        self.tell.send_if_modified(|now| {
            now.target = target;
            false
        });
    }

    /// Tells how far a connect is, and gives what was told. Nothing follows its end.
    ///
    /// Its end and a cancellation have one order. When the cancellation was first, a success
    /// that was just found out is none: its link is about to be disconnected, and it may not
    /// open a sign-in page. A failure is none either: what was being ended found nothing more.
    /// The same holds when NetworkManager is another one by now, and then nobody cancelled it:
    /// it is lost. Of the two, the one that was first is told.
    ///
    /// The last revision is for an end. A connect that would need it for anything else has
    /// failed, and is ended: it is never counted from the beginning again, and it never
    /// succeeds without having told so.
    pub(crate) fn step(&self, step: ConnectStep) -> Option<ConnectProgress> {
        let is_cancelled = matches!(step, ConnectStep::Cancelled { .. });
        self.tell_step(step.is_over(), is_cancelled, || step)
    }

    /// The same for one that has failed. `failed` is asked only if that is what is told: it can
    /// write a ticket into the log, and somebody has to have it.
    pub(crate) fn fail(&self, failed: impl FnOnce() -> ConnectFailed) -> Option<ConnectProgress> {
        self.tell_step(true, false, || ConnectStep::Failed(Box::new(failed())))
    }

    fn tell_step(
        &self,
        over: bool,
        is_cancelled: bool,
        step: impl FnOnce() -> ConnectStep,
    ) -> Option<ConnectProgress> {
        // Asks the bus, so not while the table is locked: a cancellation must not wait for it.
        let nm = over.then(|| Some(Arc::clone(&self.operations.table().get(&self.id)?.nm)));
        let lost = nm
            .flatten()
            .is_some_and(|nm| nm.ensure_current_owner().is_err());
        let table = self.operations.table();
        let entry = table.get(&self.id)?;
        let cancelled = self.cancellation.load(Ordering::Acquire) && !entry.lost;
        let was_first = if !over {
            None
        } else if lost && !cancelled || entry.lost {
            Some(ConnectStep::Lost)
        } else if cancelled || is_cancelled {
            let timed_out = entry.timed_out;
            Some(ConnectStep::Cancelled { timed_out })
        } else {
            None
        };
        let mut told = None;
        self.tell.send_if_modified(|now| {
            let Some(revision) = now.revision.next().filter(|_| !now.step.is_over()) else {
                return false;
            };
            now.revision = revision;
            now.step = if revision == Revision::MAX && !over {
                self.cancellation.store(true, Ordering::Release);
                told_too_much()
            } else {
                was_first.unwrap_or_else(step)
            };
            told = Some(now.clone());
            true
        });
        told
    }
}

fn told_too_much() -> ConnectStep {
    let message = "the connect told more than can be counted";
    let error = DomainError::internal(ErrorOperation::Connect, message);
    let report = ErrorReport::from_error(&error.into(), ErrorOperation::Connect);
    ConnectStep::Failed(Box::new(ConnectFailed {
        reason: None,
        failure: report.failure(),
        attempt: Attempt::NotTried {
            recovery_prompt: None,
        },
    }))
}

impl<S> Drop for Operation<S> {
    fn drop(&mut self) {
        let mut table = self.operations.table();
        match table.get_mut(&self.id) {
            Some(entry) if entry.owner.is_some() => entry.ended = Some(Instant::now()),
            _ => {
                table.remove(&self.id);
            }
        }
        drop(table);
        self.operations.ended.notify_all();
    }
}
