//! Changes of the battery that may ask for a password. One of them belongs to the connection
//! that began it: another one can neither see nor cancel it.
use std::{
    collections::HashMap,
    future::Future,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
    time::Duration,
};

use bar_api::power::{
    battery::{Changed, NotChanged},
    operations::{
        Change, Going, Handler, KEPT, LookupOperation, NoOperation, NotStarted, Operation, Start,
    },
};
use futures::{FutureExt as _, future::BoxFuture, stream};
use shelllist_daemon_core::socket::{Answer, NotDone, Refused, Unknown};
use shelllist_daemon_tokio::frames::{Asker, Caller, States, new_ticket};
use tokio::{sync::watch, time::Instant};

use super::{super::work::Work, PowerDaemon};
use crate::battery::authorization;

/// After that it is cancelled.
const BUDGET: Duration = Duration::from_secs(300);
const CAPACITY: usize = 64;

/// What makes a change, asks for the password where one is needed, and hears of its cancellation.
type Make = dyn Fn(Change) -> BoxFuture<'static, Answer<Changed, NotChanged>> + Send + Sync;

#[derive(Clone)]
pub(super) struct Operations {
    store: Arc<Mutex<Store>>,
    work: Work,
    make: Arc<Make>,
}

struct Store {
    /// No other start of the daemon has it, so no name is ever used twice.
    epoch: String,
    last: u64,
    entries: HashMap<String, Entry>,
}

struct Entry {
    owner: String,
    /// The owner is gone, and with it everybody who could ask.
    abandoned: bool,
    cancel: watch::Sender<bool>,
    now: watch::Sender<Operation>,
    finished: Option<Instant>,
}

impl Entry {
    fn cancel(&self) {
        // First the word and then the deed: when it ends, it is known why.
        self.now.send_if_modified(|operation| {
            let news = !operation.is_over() && !operation.cancellation_requested;
            operation.cancellation_requested |= news;
            news
        });
        self.cancel.send_replace(true);
    }

    fn is_kept(&self) -> bool {
        self.finished.is_none_or(|time| time.elapsed() < KEPT)
    }
}

impl Operations {
    pub(super) fn new(
        work: Work,
        make: impl Fn(Change) -> BoxFuture<'static, Answer<Changed, NotChanged>> + Send + Sync + 'static,
    ) -> Self {
        let store = Store {
            epoch: crate::state::publication::epoch(),
            last: 0,
            entries: HashMap::new(),
        };
        Self {
            store: Arc::new(Mutex::new(store)),
            work,
            make: Arc::new(make),
        }
    }

    /// Nothing of the change is made when this refuses.
    fn start(&self, caller: &Caller, change: Change) -> Answer<Operation, NotStarted> {
        let Some(going) = self.work.begin() else {
            return Err(Refused::NotDone(NotDone::Stopping));
        };
        let mut store = self.store.lock().unwrap();
        store.entries.retain(|_, entry| entry.is_kept());
        if store.entries.values().any(|it| it.finished.is_none()) {
            return Err(Refused::Said(NotStarted::AnotherRuns));
        }
        if store.entries.len() >= CAPACITY {
            return Err(Refused::NotDone(NotDone::Busy));
        }
        store.last += 1;
        let id = format!("battery-operation-{}-{}", store.epoch, store.last);
        let operation = Operation {
            id: id.clone(),
            cancellation_requested: false,
            outcome: None,
        };
        let entry = Entry {
            owner: caller.id().into(),
            abandoned: false,
            cancel: watch::Sender::new(false),
            now: watch::Sender::new(operation.clone()),
            finished: None,
        };
        let cancelled = entry.cancel.subscribe();
        store.entries.insert(id.clone(), entry);
        drop(store);
        // It may have gone before the entry was there, and nobody says that twice.
        if caller.is_gone() {
            self.store.lock().unwrap().entries.remove(&id);
            return Err(Refused::NotDone(NotDone::Stopping));
        }
        let work = (self.make)(change);
        let operations = self.clone();
        tokio::spawn(async move {
            let _going = going;
            let work = AssertUnwindSafe(authorization::INTERACTIVE.scope(cancelled, work));
            let outcome = operations.within_budget(&id, work.catch_unwind()).await;
            operations.settle(&id, outcome);
        });
        Ok(operation)
    }

    /// Cancelled work is waited for: only its end says what became of the battery.
    async fn within_budget(
        &self,
        id: &str,
        work: impl Future<Output = std::thread::Result<Answer<Changed, NotChanged>>>,
    ) -> Answer<Changed, NotChanged> {
        let mut work = std::pin::pin!(work);
        let outcome = tokio::select! {
            outcome = &mut work => outcome,
            () = tokio::time::sleep(BUDGET) => {
                if let Some(entry) = self.store.lock().unwrap().entries.get(id) {
                    entry.cancel();
                }
                work.await
            }
        };
        outcome.unwrap_or_else(|_| {
            let ticket = new_ticket();
            tracing::error!(ticket, operation = id, "a change of the battery broke off");
            Err(Refused::Unknown(Unknown::Broke { ticket }))
        })
    }

    fn settle(&self, id: &str, outcome: Answer<Changed, NotChanged>) {
        let mut store = self.store.lock().unwrap();
        let Some(entry) = store.entries.get_mut(id) else {
            return;
        };
        if entry.abandoned {
            store.entries.remove(id);
            return;
        }
        entry.finished = Some(Instant::now());
        entry
            .now
            .send_modify(|operation| operation.outcome = Some(outcome));
    }

    fn find<T>(
        &self,
        id: &str,
        caller: &Caller,
        look: impl FnOnce(&Entry) -> T,
    ) -> Answer<T, NoOperation> {
        let store = self.store.lock().unwrap();
        let entry = store.entries.get(id);
        let entry = entry.filter(|it| it.owner == caller.id() && it.is_kept());
        let entry = entry.ok_or(Refused::Said(NoOperation::NotKnown))?;
        Ok(look(entry))
    }

    /// What goes on is cancelled and then forgotten, and nothing else begins before its end.
    pub(super) fn release(&self, owner: &str) {
        let mut store = self.store.lock().unwrap();
        store.entries.retain(|_, entry| {
            if entry.owner != owner {
                return true;
            }
            entry.abandoned = true;
            entry.cancel();
            entry.finished.is_none()
        });
    }

    pub(super) fn cancel_all(&self) {
        let store = self.store.lock().unwrap();
        store.entries.values().for_each(Entry::cancel);
    }
}

impl Handler for PowerDaemon {
    type Caller = Asker;

    async fn start(&self, change: Change, asker: Asker) -> Answer<Operation, NotStarted> {
        let started = self.operations.start(asker.caller(), change)?;
        asker.follow::<Start>(&started.id);
        Ok(started)
    }

    async fn status(
        &self,
        request: LookupOperation,
        asker: Asker,
    ) -> Answer<Operation, NoOperation> {
        let now = |entry: &Entry| entry.now.borrow().clone();
        self.operations
            .find(&request.operation_id, asker.caller(), now)
    }

    async fn cancel(
        &self,
        request: LookupOperation,
        asker: Asker,
    ) -> Answer<Operation, NoOperation> {
        let cancel = |entry: &Entry| {
            entry.cancel();
            entry.now.borrow().clone()
        };
        self.operations
            .find(&request.operation_id, asker.caller(), cancel)
    }

    async fn going(&self, id: String, asker: Asker) -> Answer<States<Going>, NoOperation> {
        let subscribe = |entry: &Entry| entry.now.subscribe();
        let mut states = self.operations.find(&id, asker.caller(), subscribe)?;
        let first = states.borrow_and_update().clone();
        let later = stream::unfold((states, first.is_over()), |(mut states, over)| async move {
            if over || states.changed().await.is_err() {
                return None;
            }
            let now = states.borrow_and_update().clone();
            let over = now.is_over();
            Some((now, (states, over)))
        });
        States::new(&first, later)
    }
}
