//! What the callers and the connection have in common: the machine, and who is behind
//! each of its numbers. Every method takes the lock for a moment and wakes, reads and
//! drops what belongs to others only after it has let go of it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::task::AtomicWaker;
use serde::Deserialize;
use serde_json::value::RawValue;
use shelllist_daemon_core::{
    ApiIdentity, ClientMessage, ClientRequest, ServerMessage, WireError, read_body,
};

use crate::Limits;
use crate::error::{Error, NotSent, Why, describe};
use crate::inbox::{Inbox, Post, Update};
use crate::machine::{CallId, ControlId, Machine, Presence, Request, SubId, Word};

/// The daemon's envelope as text, for whoever knows its type.
pub(crate) type Reply = Result<Box<RawValue>, Error>;
type Done = Box<dyn FnOnce(Reply) + Send>;
/// Something to do for others once the lock is free.
type Errand = Box<dyn FnOnce() + Send>;

/// The reader of a subscription, whatever type its events have.
pub(crate) trait Reader: Send + Sync {
    fn began(&self);
    fn away(&self, why: Why);
    fn refused(&self, error: Error);
    fn event(&self, text: &str);
    fn close(&self);
}

/// The last presence that was not read yet.
pub(crate) type Watch = Post<Option<Presence>>;

pub(crate) struct Shared {
    api: ApiIdentity,
    limits: Limits,
    start: Instant,
    last_id: AtomicU64,
    state: Mutex<State>,
    /// The task that has the connection.
    driver: AtomicWaker,
}

struct State {
    machine: Machine,
    calls: HashMap<CallId, Pending>,
    readers: HashMap<SubId, Arc<dyn Reader>>,
    watches: HashMap<u64, Arc<Watch>>,
    /// Nobody can ask for anything any more.
    left: bool,
    /// The task with the connection has ended.
    stopped: bool,
}

struct Pending {
    /// Until it is written.
    line: String,
    done: Done,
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

/// What every reply and event of a daemon says of itself.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    protocol: Cow<'a, str>,
    version: u32,
    subscription_id: Option<Cow<'a, str>>,
}

impl State {
    fn errands(&mut self, words: Vec<Word>) -> Vec<Errand> {
        let mut errands: Vec<Errand> = Vec::new();
        for word in words {
            let (id, error) = match word {
                Word::NotSent(id, why) => (id, Error::NotSent(why)),
                Word::Unknown(id, why) => (id, Error::Unknown(why)),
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
                errands.push(Box::new(move || (pending.done)(Err(error))));
            }
        }
        errands
    }
}

impl Shared {
    pub(crate) fn new(api: ApiIdentity, limits: Limits) -> Self {
        Self {
            api,
            start: Instant::now(),
            last_id: AtomicU64::new(0),
            state: Mutex::new(State {
                machine: Machine::new(limits.clone()),
                calls: HashMap::new(),
                readers: HashMap::new(),
                watches: HashMap::new(),
                left: false,
                stopped: false,
            }),
            limits,
            driver: AtomicWaker::new(),
        }
    }

    pub(crate) const fn api(&self) -> ApiIdentity {
        self.api
    }

    pub(crate) const fn limits(&self) -> &Limits {
        &self.limits
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn at(&self, moment: Instant) -> u64 {
        let passed = moment.saturating_duration_since(self.start).as_millis();
        u64::try_from(passed).unwrap_or(u64::MAX)
    }

    fn now(&self) -> u64 {
        self.at(Instant::now())
    }

    pub(crate) fn new_id(&self) -> u64 {
        self.last_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    // For the callers.

    /// `done` is told what became of the request, in any case and once, unless
    /// [`Self::let_go`] comes first.
    pub(crate) fn call(&self, id: CallId, line: String, patience: Duration, done: Done) {
        // The clock counts whole milliseconds, so one more: never less than was asked.
        let patience = u64::try_from(patience.as_millis()).unwrap_or(u64::MAX);
        let deadline = self.now().saturating_add(patience).saturating_add(1);
        let mut state = self.lock();
        match state.machine.call(id, line.len(), deadline) {
            Ok(()) => {
                state.calls.insert(id, Pending { line, done });
                drop(state);
                self.driver.wake();
            }
            Err(why) => {
                drop(state);
                done(Err(Error::NotSent(why)));
            }
        }
    }

    pub(crate) fn let_go(&self, id: CallId) {
        let mut state = self.lock();
        state.machine.let_go(id);
        let pending = state.calls.remove(&id);
        drop(state);
        drop(pending);
        self.driver.wake();
    }

    pub(crate) fn subscribe(&self, id: SubId, streams: Vec<String>, reader: Arc<dyn Reader>) {
        let mut state = self.lock();
        if state.stopped {
            drop(state);
            return reader.close();
        }
        // Under the lock, so that nothing newer can come before it.
        if let Presence::Away(why) = state.machine.presence() {
            reader.away(why.clone());
        }
        state.machine.subscribe(id, streams);
        state.readers.insert(id, reader);
        drop(state);
        self.driver.wake();
    }

    pub(crate) fn unsubscribe(&self, id: SubId) {
        let mut state = self.lock();
        state.machine.unsubscribe(id);
        let reader = state.readers.remove(&id);
        drop(state);
        drop(reader);
        self.driver.wake();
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
        self.driver.wake();
    }

    pub(crate) fn leave(&self) {
        self.lock().left = true;
        self.driver.wake();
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
        log::info!("{} is here", self.api.protocol);
    }

    pub(crate) fn lost(&self, why: Why) {
        let before = self.presence();
        if before != Presence::Away(why.clone()) {
            log::info!("{} is away: {why}", self.api.protocol);
        }
        let now = self.now();
        self.change(|machine, words| machine.lost(now, why, words));
    }

    fn change(&self, change: impl FnOnce(&mut Machine, &mut Vec<Word>)) {
        let mut words = Vec::new();
        let mut state = self.lock();
        change(&mut state.machine, &mut words);
        let errands = state.errands(words);
        drop(state);
        errands.into_iter().for_each(|it| it());
    }

    /// The next line to write, with its end. What was sent has a time by which it must be
    /// answered, so [`Self::turn`] has to look again.
    pub(crate) fn poll_line(&self, cx: &mut Context<'_>) -> Poll<String> {
        self.driver.register(cx.waker());
        let now = self.now();
        let mut state = self.lock();
        loop {
            let Some(request) = state.machine.next_request(now) else {
                return Poll::Pending;
            };
            let request = match request {
                Request::Call(id) => {
                    let Some(pending) = state.calls.get_mut(&id) else {
                        continue;
                    };
                    let line = std::mem::take(&mut pending.line);
                    drop(state);
                    self.driver.wake();
                    return Poll::Ready(line);
                }
                Request::Subscribe(id, streams) => ClientRequest::Subscribe {
                    id: id.to_wire(),
                    streams,
                },
                Request::Cancel(id, name) => ClientRequest::Cancel {
                    id: id.to_wire(),
                    request_id: name,
                },
            };
            let request = ClientMessage {
                request,
                route: None,
            };
            if let Ok(line) = to_line(&request) {
                drop(state);
                self.driver.wake();
                return Poll::Ready(line);
            }
        }
    }

    /// A line from the daemon. An error ends the connection.
    pub(crate) fn line(&self, line: &str) -> Result<(), Why> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let message = ServerMessage::parse(line)
            .map_err(|error| Why::Broken(format!("not a message: {}", describe(&error))))?;
        match message {
            ServerMessage::Response { id, result, .. } => {
                let reply = match result {
                    Ok(reply) => match self.is_ours(reply.get()) {
                        Ok(_) => Ok(reply),
                        Err(Some(why)) => {
                            self.foreign(why);
                            return Ok(());
                        }
                        // Whoever asked is told that it cannot be read.
                        Err(None) => Ok(reply),
                    },
                    Err(refusal) => Err(refusal.into()),
                };
                if let Some(id) = CallId::from_wire(&id) {
                    self.answered(id, reply);
                } else if let Some(id) = ControlId::from_wire(&id) {
                    self.controlled(id, reply);
                }
            }
            ServerMessage::Event { stream, event, .. } => {
                let name = match self.is_ours(event.get()) {
                    Ok(envelope) => envelope.subscription_id,
                    Err(Some(why)) => {
                        self.foreign(why);
                        return Ok(());
                    }
                    // Those who listen there are told that they missed something.
                    Err(None) => None,
                };
                let state = self.lock();
                let ids = state.machine.event(name.as_deref(), &stream);
                let readers = ids.iter().filter_map(|id| state.readers.get(id).cloned());
                let readers: Vec<_> = readers.collect();
                drop(state);
                for reader in readers {
                    reader.event(event.get());
                }
            }
            // It does not say which request it could not read, so somebody would wait
            // for nothing.
            ServerMessage::ProtocolError(error) => {
                return Err(Why::Broken(format!("it could not read a request: {error}")));
            }
            ServerMessage::TransportError(error) => return Err(Why::Broken(error)),
            ServerMessage::Other(kind) => {
                log::debug!("{} sent a line of kind {kind}", self.api.protocol);
            }
        }
        Ok(())
    }

    /// `Some` if it is another protocol, `None` if it is not readable at all.
    fn is_ours<'a>(&self, text: &'a str) -> Result<Envelope<'a>, Option<Why>> {
        let envelope: Envelope<'_> = serde_json::from_str(text).map_err(|_| None)?;
        if envelope.protocol == self.api.protocol && envelope.version == self.api.version {
            return Ok(envelope);
        }
        Err(Some(Why::OtherApi {
            protocol: envelope.protocol.into_owned(),
            version: envelope.version,
        }))
    }

    fn foreign(&self, why: Why) {
        if self.presence() == Presence::Away(why.clone()) {
            return;
        }
        log::error!(
            "{} {} is expected, and {why}",
            self.api.protocol,
            self.api.version
        );
        let now = self.now();
        self.change(|machine, words| machine.foreign(now, why, words));
    }

    fn answered(&self, id: CallId, reply: Reply) {
        let mut state = self.lock();
        let waits = state.machine.answered(id);
        let pending = state.calls.remove(&id).filter(|_| waits);
        drop(state);
        // Reads the result into its type, here and not on the thread that draws.
        if let Some(pending) = pending {
            (pending.done)(reply);
        }
    }

    fn controlled(&self, id: ControlId, reply: Reply) {
        #[derive(Deserialize)]
        struct Subscribed {
            subscription: Subscription,
        }
        #[derive(Deserialize)]
        struct Subscription {
            id: String,
        }
        let name = reply.and_then(|reply| {
            let body: Result<Subscribed, WireError> = read_body(self.api, reply.get());
            Ok(body?.subscription.id)
        });
        let now = self.now();
        let mut state = self.lock();
        // The end of a subscription has another answer, or none; nobody is told of it.
        let (sub, error) = match name {
            Ok(name) => (state.machine.accepted(id, name), None),
            Err(error) => (state.machine.refused(now, id), Some(error)),
        };
        let reader = sub.and_then(|it| state.readers.get(&it).cloned());
        drop(state);
        match (reader, error) {
            (Some(reader), None) => reader.began(),
            (Some(reader), Some(error)) => {
                log::warn!("{} refused a subscription: {error}", self.api.protocol);
                reader.refused(error);
            }
            (None, _) => {}
        }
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

/// How the numbers are written in the messages.
trait Numbered: Sized {
    const PREFIX: &'static str;
    fn number(&self) -> u64;
    fn from_number(number: u64) -> Self;

    fn to_wire(&self) -> String {
        format!("{}{}", Self::PREFIX, self.number())
    }

    fn from_wire(id: &str) -> Option<Self> {
        let number = id.strip_prefix(Self::PREFIX)?.parse().ok()?;
        Some(Self::from_number(number))
    }
}

impl Numbered for CallId {
    const PREFIX: &'static str = "call-";
    fn number(&self) -> u64 {
        self.0
    }
    fn from_number(number: u64) -> Self {
        Self(number)
    }
}

impl Numbered for ControlId {
    const PREFIX: &'static str = "control-";
    fn number(&self) -> u64 {
        self.0
    }
    fn from_number(number: u64) -> Self {
        Self(number)
    }
}

/// The text of a call with its end, or why there is none.
pub(crate) fn call_line<C: shelllist_daemon_core::Call>(
    id: CallId,
    params: &C::Params,
    longest: usize,
) -> Result<String, NotSent>
where
    C::Params: serde::Serialize,
{
    let message = ClientMessage::call::<C>(id.to_wire(), params, None);
    let line = message.and_then(|it| to_line(&it));
    let line = line.map_err(|_| NotSent::Unwritable)?;
    // The daemon does not count the line feed.
    if line.len() > longest + 1 {
        return Err(NotSent::TooLarge);
    }
    Ok(line)
}

fn to_line(message: &ClientMessage) -> serde_json::Result<String> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    Ok(line)
}

/// Reads events of one type into an inbox.
pub(crate) struct Typed<E, F> {
    pub(crate) post: Arc<Post<Inbox<E>>>,
    pub(crate) read: F,
}

impl<E, F> Reader for Typed<E, F>
where
    E: Send,
    F: Fn(&str) -> Result<Option<E>, WireError> + Send + Sync,
{
    fn began(&self) {
        self.post.put(Inbox::began);
    }

    fn away(&self, why: Why) {
        self.post.put(|it| it.away(why));
    }

    fn refused(&self, error: Error) {
        self.post.put(|it| it.refused(error));
    }

    fn event(&self, text: &str) {
        match (self.read)(text) {
            Ok(Some(event)) => self.post.put(|it| it.event(event, text.len())),
            // Of a newer daemon, to be passed over.
            Ok(None) => {}
            Err(error) => {
                log::warn!("an event cannot be read: {}", describe(&error));
                self.post.put(|it| it.missed(1));
            }
        }
    }

    fn close(&self) {
        self.post.close();
    }
}

/// For [`crate::Subscription`], which reads one update at a time.
pub(crate) fn poll_update<E>(
    post: &Post<Inbox<E>>,
    cx: &mut Context<'_>,
) -> Poll<Option<Update<E>>> {
    post.poll(cx, Inbox::pop)
}
