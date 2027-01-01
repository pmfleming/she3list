//! What the callers and the connection have in common: the machine, and who is behind
//! each of its numbers. Every method takes the lock for a moment and wakes, reads and
//! drops what belongs to others only after it has let go of it.
//!
//! What the bytes are is not known here. `json` and `framed` say it, each with a [`Wire`].

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_io::Async;
use futures::task::AtomicWaker;

use crate::Limits;
use crate::error::{Failed, Why};
use crate::inbox::{Inbox, Post, Update};
use crate::machine::{CallId, Machine, Presence, SubId, Word};

/// Something to do for others once the lock is free.
type Errand = Box<dyn FnOnce() + Send>;

/// How a daemon is spoken to.
pub(crate) trait Wire: Sized + Send + Sync + 'static {
    /// What a subscription asks for.
    type Wanted: Clone + Send;
    /// What it is called on a connection.
    type Name: Send;
    /// A request, and who waits for it.
    type Pending: Pending;
    /// The reader of a subscription.
    type Reader: ?Sized + Listener;
    /// What is known of one connection beyond the machine.
    type Open: Default + Send;
    /// The bytes of one connection that are no whole message yet.
    type Reading: Send;
    /// One message on its way out.
    type Sending: Send;

    /// Of the daemon, for the log.
    fn name(&self) -> &str;

    /// What both sides say of themselves before anything else.
    fn open(
        &self,
        limits: &Limits,
        stream: &Async<UnixStream>,
    ) -> impl Future<Output = Result<(), Why>> + Send;

    fn reading(limits: &Limits) -> Self::Reading;

    /// Takes what has come. An error ends the connection.
    fn read(shared: &Shared<Self>, reading: &mut Self::Reading, bytes: &[u8]) -> Result<(), Why>;

    /// The next message, if there is one to write.
    fn next(state: &mut State<Self>, now: u64) -> Option<Self::Sending>;

    fn send(
        stream: &Async<UnixStream>,
        message: Self::Sending,
    ) -> impl Future<Output = io::Result<()>> + Send;

    /// The daemon may have this request, and nobody waits for it any more.
    fn nobody_waits(_open: &mut Self::Open, _pending: &Self::Pending) {}

    /// Nobody reads this any more, which the machine may not know of.
    fn nobody_reads(_state: &mut State<Self>, _id: SubId) {}

    /// The connection is over. Gives the readers for whom nothing will come on another one.
    fn lost(state: &mut State<Self>) -> Vec<Arc<Self::Reader>> {
        state.open = Self::Open::default();
        Vec::new()
    }
}

/// Somebody who waits for an answer.
pub(crate) trait Pending: Send + 'static {
    /// There will be none.
    fn fail(self, failed: Failed);

    /// Whoever asked has gone. Somebody may still hope for what follows.
    fn let_go(self)
    where
        Self: Sized,
    {
    }
}

/// Somebody who listens to a subscription, whatever type its events have.
pub(crate) trait Listener: Send + Sync + 'static {
    fn away(&self, why: Why);
    fn close(&self);
}

/// The last presence that was not read yet.
pub(crate) type Watch = Post<Option<Presence>>;

pub(crate) struct Shared<W: Wire> {
    pub(crate) wire: W,
    limits: Limits,
    start: Instant,
    last_id: AtomicU64,
    state: Mutex<State<W>>,
    /// The task that has the connection.
    driver: AtomicWaker,
}

pub(crate) struct State<W: Wire> {
    pub(crate) machine: Machine<W::Wanted, W::Name>,
    pub(crate) calls: HashMap<CallId, W::Pending>,
    pub(crate) readers: HashMap<SubId, Arc<W::Reader>>,
    pub(crate) open: W::Open,
    watches: HashMap<u64, Arc<Watch>>,
    /// Nobody can ask for anything any more.
    left: bool,
    /// The task with the connection has ended.
    stopped: bool,
}

/// What the task with the connection has to do next.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Connect,
    /// The daemon does not answer.
    GiveUp,
    /// Everybody has gone.
    End,
}

impl<W: Wire> State<W> {
    fn errands(&mut self, words: Vec<Word>) -> Vec<Errand> {
        let mut errands: Vec<Errand> = Vec::new();
        for word in words {
            let (id, failed) = match word {
                Word::NotSent(id, why) => (id, Failed::NotSent(why)),
                Word::Unknown(id, why) => (id, Failed::Unknown(why)),
                Word::Presence(presence) => {
                    for watch in self.watches.values() {
                        let watch = watch.clone();
                        let presence = presence.clone();
                        errands.push(Box::new(move || watch.put(|it| *it = Some(presence))));
                    }
                    if let Presence::Away(why) = presence {
                        for reader in self.readers.values() {
                            let reader = reader.clone();
                            let why = why.clone();
                            errands.push(Box::new(move || reader.away(why)));
                        }
                    }
                    continue;
                }
            };
            if let Some(pending) = self.calls.remove(&id) {
                W::nobody_waits(&mut self.open, &pending);
                errands.push(Box::new(move || pending.fail(failed)));
            }
        }
        errands
    }
}

impl<W: Wire> Shared<W> {
    pub(crate) fn new(wire: W, limits: Limits) -> Self {
        Self {
            wire,
            start: Instant::now(),
            last_id: AtomicU64::new(0),
            state: Mutex::new(State {
                machine: Machine::new(limits.clone()),
                calls: HashMap::new(),
                readers: HashMap::new(),
                open: W::Open::default(),
                watches: HashMap::new(),
                left: false,
                stopped: false,
            }),
            limits,
            driver: AtomicWaker::new(),
        }
    }

    pub(crate) const fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State<W>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something has changed that the task with the connection has to look at.
    pub(crate) fn wake(&self) {
        self.driver.wake();
    }

    fn at(&self, moment: Instant) -> u64 {
        let passed = moment.saturating_duration_since(self.start).as_millis();
        u64::try_from(passed).unwrap_or(u64::MAX)
    }

    pub(crate) fn now(&self) -> u64 {
        self.at(Instant::now())
    }

    pub(crate) fn new_id(&self) -> u64 {
        self.last_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    // For the callers.

    /// `pending` is told what became of the request, in any case and once, unless
    /// [`Self::let_go`] comes first.
    pub(crate) fn call(&self, id: CallId, bytes: usize, patience: Duration, pending: W::Pending) {
        // The clock counts whole milliseconds, so one more: never less than was asked.
        let patience = u64::try_from(patience.as_millis()).unwrap_or(u64::MAX);
        let deadline = self.now().saturating_add(patience).saturating_add(1);
        let mut state = self.lock();
        match state.machine.call(id, bytes, deadline) {
            Ok(()) => {
                state.calls.insert(id, pending);
                drop(state);
                self.wake();
            }
            Err(why) => {
                drop(state);
                pending.fail(Failed::NotSent(why));
            }
        }
    }

    pub(crate) fn let_go(&self, id: CallId) {
        let mut state = self.lock();
        state.machine.let_go(id);
        let pending = state.calls.remove(&id);
        if let Some(pending) = &pending {
            W::nobody_waits(&mut state.open, pending);
        }
        drop(state);
        if let Some(pending) = pending {
            pending.let_go();
        }
        self.wake();
    }

    pub(crate) fn subscribe(&self, id: SubId, wanted: W::Wanted, reader: Arc<W::Reader>) {
        let mut state = self.lock();
        if state.stopped {
            drop(state);
            return reader.close();
        }
        // Under the lock, so that nothing newer can come before it.
        if let Presence::Away(why) = state.machine.presence() {
            reader.away(why.clone());
        }
        state.machine.subscribe(id, wanted);
        state.readers.insert(id, reader);
        drop(state);
        self.wake();
    }

    pub(crate) fn unsubscribe(&self, id: SubId) {
        let mut state = self.lock();
        state.machine.unsubscribe(id);
        let reader = state.readers.remove(&id);
        W::nobody_reads(&mut state, id);
        drop(state);
        drop(reader);
        self.wake();
    }

    /// The reader of a subscription has heard that it missed something.
    pub(crate) fn read_on(&self, id: SubId) {
        if self.lock().machine.read_on(id) {
            self.wake();
        }
    }

    pub(crate) fn presence(&self) -> Presence {
        self.lock().machine.presence().clone()
    }

    pub(crate) fn watch(&self, id: u64) -> Arc<Watch> {
        let mut state = self.lock();
        let watch = Arc::new(Watch::new(Some(state.machine.presence().clone())));
        if state.stopped {
            watch.close();
        }
        state.watches.insert(id, watch.clone());
        watch
    }

    pub(crate) fn unwatch(&self, id: u64) {
        let watch = self.lock().watches.remove(&id);
        drop(watch);
    }

    pub(crate) fn hurry(&self) {
        let now = self.now();
        self.lock().machine.hurry(now);
        self.wake();
    }

    pub(crate) fn leave(&self) {
        self.lock().left = true;
        self.wake();
    }

    // For the task with the connection.

    /// Lets time pass until there is something to do for the connection as such.
    pub(crate) async fn turn(&self) -> Turn {
        let mut timer = async_io::Timer::never();
        let mut set = None;
        std::future::poll_fn(|cx| {
            self.driver.register(cx.waker());
            loop {
                let now = self.now();
                let mut state = self.lock();
                if state.left {
                    return Poll::Ready(Turn::End);
                }
                let mut words = Vec::new();
                state.machine.tick(now, &mut words);
                let errands = state.errands(words);
                let turn = if state.machine.gives_up(now) {
                    Some(Turn::GiveUp)
                } else if state.machine.connects(now) {
                    Some(Turn::Connect)
                } else {
                    None
                };
                let next = state.machine.next_wake();
                drop(state);
                errands.into_iter().for_each(|it| it());
                if let Some(turn) = turn {
                    return Poll::Ready(turn);
                }
                if set != next {
                    set = next;
                    let at = next.and_then(|it| self.start.checked_add(Duration::from_millis(it)));
                    timer = at.map_or_else(async_io::Timer::never, async_io::Timer::at);
                }
                if std::pin::Pin::new(&mut timer).poll(cx).is_pending() {
                    return Poll::Pending;
                }
                set = None;
            }
        })
        .await
    }

    pub(crate) fn connected(&self) {
        let now = self.now();
        self.change(|machine, words| machine.connected(now, words));
        log::info!("{} is here", self.wire.name());
    }

    pub(crate) fn lost(&self, why: Why) {
        let before = self.presence();
        if before != Presence::Away(why.clone()) {
            match why {
                // Waiting does not help, so somebody has to know.
                Why::Mismatch(_) => log::error!("{} cannot be used: {why}", self.wire.name()),
                _ => log::info!("{} is away: {why}", self.wire.name()),
            }
        }
        let now = self.now();
        self.change(|machine, words| machine.lost(now, why, words));
        let over = W::lost(&mut self.lock());
        over.iter().for_each(|it| it.close());
    }

    pub(crate) fn change(
        &self,
        change: impl FnOnce(&mut Machine<W::Wanted, W::Name>, &mut Vec<Word>),
    ) {
        let mut words = Vec::new();
        let mut state = self.lock();
        change(&mut state.machine, &mut words);
        let errands = state.errands(words);
        drop(state);
        errands.into_iter().for_each(|it| it());
    }

    /// The next message to write. What was sent has a time by which it must be answered,
    /// so [`Self::turn`] has to look again.
    pub(crate) fn poll_next(&self, cx: &mut Context<'_>) -> Poll<W::Sending> {
        self.driver.register(cx.waker());
        let now = self.now();
        let next = W::next(&mut self.lock(), now);
        next.map_or(Poll::Pending, |next| {
            self.wake();
            Poll::Ready(next)
        })
    }

    /// The connection has no task any more.
    pub(crate) fn stop(&self) {
        let mut state = self.lock();
        state.stopped = true;
        let words = state.machine.stop();
        let errands = state.errands(words);
        let readers = std::mem::take(&mut state.readers);
        let watches = std::mem::take(&mut state.watches);
        drop(state);
        errands.into_iter().for_each(|it| it());
        readers.values().for_each(|it| it.close());
        watches.values().for_each(|it| it.close());
    }
}

/// For [`crate::Subscription`], which reads one update at a time.
pub(crate) fn poll_update<E, R>(
    post: &Post<Inbox<E, R>>,
    cx: &mut Context<'_>,
) -> Poll<Option<Update<E, R>>> {
    post.poll(cx, Inbox::pop)
}
