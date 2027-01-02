//! The door of a daemon that speaks frames: the listener for
//! [`shelllist_daemon_core::socket`], which says what the bytes are.
//!
//! A daemon has this door or the one for lines of JSON ([`JsonlListener`]), at the same
//! path and never both: the lock beside the socket keeps the second out.
//!
//! What the daemon is, it says with the `Handler`s of its tables and
//! [`serve_tables!`](crate::serve_tables), which make a [`FrameService`] for the listener.
//! Everything else is decided here.
//!
//! # Who comes in
//!
//! - **The user id is checked first**, as at the other door, before anything is read or sent.
//!   Somebody else's connection is closed.
//! - **Nobody is turned away in real use.** There may be 512 connections
//!   ([`FrameLimits::connections`]), which leaves half of the usual 1024 file descriptors to
//!   the daemon. One more is closed without an opening. That so many are open is a fault of a
//!   program, so the journal has a warning long before: once each time their number rises to 64
//!   ([`FrameLimits::many_connections`]). A connection counts from its first moment, so those
//!   that never say who they are count too, but not for long:
//! - **The opening has 5 seconds** ([`FrameLimits::opening`]), in both directions together. A
//!   program that speaks lines of JSON sends fewer than 72 bytes and waits. It is cut off then.
//! - On a mismatch the connection is closed, and nothing after the opening is read. The journal
//!   has which of the three cases it was, and the fingerprints of both sides. Nothing else of
//!   what was sent is ever in it. Nobody negotiates: two builds that meet are a fault of the
//!   installation.
//!
//! # Numbers
//!
//! - **They go up.** A number that is not above all earlier ones on its connection closes the
//!   connection. So no number is used twice, and the listener keeps one number to know that.
//! - Every number has one last frame, and nothing comes after it: an `Answer` or an `Ended`.
//! - A `Stop` for a number that is over has crossed with its last frame, and means nothing. A
//!   `Stop` for one that was never used closes the connection.
//!
//! # Calls
//!
//! - **A call gets one `Answer`, and that is its last frame**, with one exception:
//! - **Work that goes on after its answer.** A method with `then:` in its declaration is
//!   followed, after a *result*, by that stream under the same number: the whole state, the
//!   events, and `Ended` as the last frame. The daemon says which part of the stream it is
//!   ([`Asker::follow`]), and from then on the number is a watch like any other: the same
//!   rules for slow readers, for `Stop` and for how many there may be. If the daemon says no
//!   part, `Ended::Finished` comes at once. After a *refusal* nothing follows, whoever
//!   refused.
//! - **A call can be stopped before its answer.** Its last frame is then `Ended::Stopped`, and
//!   no answer comes. What becomes of the work is the rule of its
//!   [`ExecutionMode`], the same as when the caller goes away or the time is up: a `Read` is
//!   dropped, everything else goes on to its end and nobody hears of it. So `Ended::Stopped`
//!   does not say that nothing happened.
//! - It is turned away with [`NotDone`], before the method is called, when: nobody serves the
//!   method, its parameters are over the limit of the method, there are too many calls of this
//!   caller, of this method ([`MethodPolicy`]) or in all ([`FrameLimits::calls`]), too much
//!   abandoned work still runs ([`FrameLimits::abandoned`]), or the daemon is going away. The
//!   connection goes on after each of these.
//! - A call has its place until its answer is written. A caller that does not read its answers
//!   runs out of places, not the daemon out of memory.
//! - **The body of a request has 30 seconds** to be whole once its header is there
//!   ([`FrameLimits::request`]). After that the connection is closed. A caller that has sent no
//!   header may be silent for as long as it likes.
//! - **Requests have a limit for the whole daemon**, 192 MiB ([`FrameLimits::all_request_bytes`]).
//!   Each counts from its header until its work has ended, whether its caller is still there or
//!   not. One for which there is no room is skipped and turned away with [`NotDone::Busy`]. One of
//!   64 KiB or less does not count and always has room, so nobody is kept from asking something
//!   small.
//! - **Answers that are not written have one too**, also 192 MiB
//!   ([`FrameLimits::all_answer_bytes`]), and one connection may have half of it. They do not
//!   share with states, which can be asked for again. An answer for which there is no room is
//!   lost: the caller gets [`Unknown::Unwritable`], and the journal a warning. One of 64 KiB or
//!   less does not count and is always kept.
//! - After the time of its method the answer is [`Unknown::Late`]. If the method panics it is
//!   [`Unknown::Broke`] with a ticket, and the journal has the same ticket.
//! - A method that is declared without a policy has the limits of [`MethodPolicy::new`], and
//!   counts as an effect: nobody has said that it may be dropped.
//!
//! # Watches
//!
//! - The first event is the whole state, always. It has 30 seconds ([`FrameLimits::state`]).
//! - **One encoded event goes to all watchers.** The service gives the same [`Arc<Body>`] to
//!   each, and each gets a header of its own.
//! - **A slow reader** may have 16 events of a watch unsent, and 4 MiB of them
//!   ([`FrameLimits::unsent_events`], [`FrameLimits::unsent_event_bytes`]); a single event may
//!   be larger. When there is one more, all that wait are thrown away. The reader gets
//!   `Event::Missed` with their number when it has read what was before them, and then the
//!   whole state. The listener asks the service for that state only then, by beginning the
//!   watch anew, so a reader that stays away costs nothing more.
//! - **A frame has 5 seconds** to be taken once its first byte is offered
//!   ([`FrameLimits::write`]). After that the connection is closed: a reader that is this slow is
//!   cut off, and must connect again.
//! - **A caller has 30 seconds to catch up** ([`FrameLimits::behind`]). This is for one that
//!   takes each frame in time and never comes to the last. The time in which it lets the daemon
//!   wait is added up, and the time in which there is nothing for it is taken off again. At 30
//!   seconds the connection is closed.
//! - There may be 64 watches on a connection ([`FrameLimits::watches`]) and 1024 in all
//!   ([`FrameLimits::all_watches`]). One more ends with [`NotDone::Busy`], also one that follows
//!   an answer.
//! - **What waits to be written has a limit for the whole daemon**, 256 MiB
//!   ([`FrameLimits::all_unsent_bytes`]), and one connection may have 128 MiB of that
//!   ([`FrameLimits::unsent_bytes`]). The first state counts as an event does, and a body that
//!   several connections share counts for each. When there is no room:
//!   - An event is left out, and the reader is a slow one: `Missed`, and then the whole state.
//!   - The whole state is not kept, and nothing listens for changes of it meanwhile. When there
//!     is room for as much, that room is kept and the service is asked for the state again. After
//!     `Missed` this may take as long as it takes: who does not read is cut off after 30 seconds,
//!     and what it had is free then. It takes longer only if others are quicker to use that. A
//!     watch that begins has 30 seconds in all ([`FrameLimits::state`]) and ends with
//!     [`NotDone::Busy`] then.
//!   - While nothing at all is left, a new watch ends with [`NotDone::Busy`] at once.
//! - The end of a watch always comes. It can have 64 KiB ([`api::MOST_ENDED`]), so the watch
//!   counts until its end is written. Only when its caller has stopped it, or the daemon goes away,
//!   is its place free at once: those ends have a few bytes.
//! - If the service panics, the watch ends with [`Refused::Failed`] and a ticket.
//!
//! # The end of a connection
//!
//! - **After a bad frame** nothing more is read, and the connection is closed.
//! - When the caller closes its side the connection is over. What was not written is not.
//! - While 128 last frames wait to be written ([`FrameLimits::unsent_ends`]) nothing more is
//!   read, and before that never more than can lead to so many. So a caller who asks and never
//!   reads is held back, and a caller must read while it writes.
//! - **When the daemon goes away**, nobody can connect any more, and every watch ends with
//!   `Ended::Closing`. New calls are answered [`NotDone::Stopping`]. Calls that are under way
//!   have 3 seconds ([`FrameLimits::closing`]) and are answered. Then the connection is closed.
//! - What waits for a caller that has gone is dropped at once, and its watches are over, also
//!   while work that it has asked for goes on.
//! - [`FrameService::gone`] is told when a connection has ended, and once more after each work
//!   that went on and ended later.
//!
//! # How much there can be
//!
//! - **What a daemon declares may be at most half of what there is for it**: a state half of
//!   [`FrameLimits::unsent_bytes`], a request or an answer half of what there is for all. So a
//!   large one does not have to wait until nothing else is there.
//!   What says which part of a stream is watched may be 64 KiB, because it is kept with the watch.
//!   [`FrameListener::serve`] and [`serve_connection`] give an error at once for a daemon that
//!   declares more.
//! - The journal has a warning once each time the watches or the bytes of all callers are used
//!   up, and not again before half of them was free.
//! - The sum of all this is in `framework/contracts/socket-connection.md`.
//!
//! # Secrets
//!
//! No log line and no error has anything of a body in it. The text of a panic is not in the
//! lines of the listener either: whoever panics had the parameters. (The standard library
//! prints that text itself.) The bytes that were read are wiped once the codec has them
//! ([`ReadBuffer`](shelllist_daemon_core::ReadBuffer)).
use std::{
    future::{self, Future},
    path::Path,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, ensure};
use futures::{Stream, StreamExt, stream::BoxStream};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{CallThen, Watch},
    socket::{Body, CannotWrite, Opening},
};
// Named in the documentation.
#[allow(unused_imports)]
use shelllist_daemon_core::{
    api,
    socket::{NotDone, Refused, Unknown},
};
use tokio::{
    net::UnixStream,
    sync::{broadcast, watch},
    task::JoinSet,
};

use crate::{JsonlListener, abandoned::AbandonedWork, socket::accept_until};

mod connection;
mod outbox;
mod places;
mod refusal;
mod room;
mod shares;
mod states;
mod tables;

use places::Places;
pub use refusal::{refusal, refuse, say};
use room::Room;
use shares::{SMALL, Shares};
pub use states::States;
#[doc(hidden)]
pub use tables::of_the_macro;

/// A daemon, as the listener needs it: who it is, what it serves, and how a body becomes a
/// body. The types are the api's own business; nobody here knows one.
///
/// No daemon writes this by hand: [`serve_tables!`](crate::serve_tables) makes it from what
/// [`declare_api!`](shelllist_daemon_core::declare_api) has made, and `tests/sample_daemon.rs` is
/// a whole daemon to copy from.
pub trait FrameService: Send + Sync + 'static {
    /// The same constant that the callers have.
    const OPENING: Opening;

    /// The most bytes that its tables declare, for [`FrameListener::serve`] to see at its start
    /// whether there can be room for them. [`serve_tables!`](crate::serve_tables) knows them.
    const LARGEST: Largest = Largest::NOTHING;

    /// What is behind the number of a method. `None`: this daemon does not serve it.
    fn method(&self, method: u16) -> Option<ServedMethod>;

    /// What is behind the number of a stream. `None`: this daemon does not serve it.
    fn stream(&self, stream: u16) -> Option<ServedStream>;

    /// Does what was asked. The body it gives is an `Answer`; one that cannot be written is
    /// [`api::lost`], and for what the framework refuses there is [`api::refusal`].
    ///
    /// It is called only for a method that is served, with a body within its limit.
    fn call(
        &self,
        asker: Asker,
        method: u16,
        parameters: Body,
    ) -> impl Future<Output = Body> + Send;

    /// Begins to watch. The error is the body of an `Ended`, see [`Watched`] for the rest.
    ///
    /// It is called again for a reader that has missed something, with the same part. It may
    /// be dropped at any time, and so may what it gives.
    fn watch(
        &self,
        caller: &Caller,
        stream: u16,
        part: &Body,
    ) -> impl Future<Output = Result<Watched, Body>> + Send;

    /// The caller has gone: release what it owned. It can be told more than once.
    fn gone(&self, _caller: &Caller) -> impl Future<Output = ()> + Send {
        future::ready(())
    }
}

/// A method that a daemon serves.
#[derive(Debug, Clone, Copy)]
pub struct ServedMethod {
    /// For the journal.
    pub name: &'static str,
    /// Its limits. The one for the result is for whoever writes the answer.
    pub policy: MethodPolicy,
    /// The stream that follows a result under the number of the call.
    pub then: Option<u16>,
}

impl ServedMethod {
    /// From what the declaration has: `Method::name`, `Method::policy`, and the number of
    /// `Method::then`.
    #[must_use]
    pub fn new(name: &'static str, policy: Option<MethodPolicy>, then: Option<u16>) -> Self {
        let unsaid = MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "");
        Self {
            name,
            policy: policy.unwrap_or(unsaid),
            then,
        }
    }
}

/// A stream that a daemon serves.
#[derive(Debug, Clone, Copy)]
pub struct ServedStream {
    /// For the journal.
    pub name: &'static str,
    /// The most bytes of what says which part of it.
    pub part: u32,
}

/// The most bytes of a body, of each sort, that a daemon declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Largest {
    pub request: u32,
    pub answer: u32,
    /// The whole state, or what follows it.
    pub state: u32,
    /// What says which part of a stream is watched.
    pub part: u32,
}

impl Largest {
    pub const NOTHING: Self = Self {
        request: 0,
        answer: 0,
        state: 0,
        part: 0,
    };

    /// The larger one of each sort.
    #[must_use]
    pub const fn or(self, other: Self) -> Self {
        const fn larger(one: u32, other: u32) -> u32 {
            if one > other { one } else { other }
        }
        Self {
            request: larger(self.request, other.request),
            answer: larger(self.answer, other.answer),
            state: larger(self.state, other.state),
            part: larger(self.part, other.part),
        }
    }
}

/// Who asks: one connection, by a name that the listener made. Nothing a caller sends is in
/// it, and no two have the same, also after the daemon was started again.
#[derive(Debug, Clone)]
pub struct Caller {
    id: Arc<str>,
    gone: Arc<AtomicBool>,
}

impl Caller {
    fn new() -> Result<Self> {
        Ok(Self {
            id: crate::socket::new_owner()?,
            gone: Arc::default(),
        })
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether its connection has ended.
    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }
}

/// Who asks for one call, and what follows its answer. It fits as the `Caller` of a
/// `Handler`.
#[derive(Debug, Clone)]
pub struct Asker {
    caller: Caller,
    then: Arc<Mutex<Option<Then>>>,
}

/// A stream, and the body of the part of it.
type Then = (u16, Result<Body, CannotWrite>);

impl Asker {
    fn new(caller: Caller) -> Self {
        Self {
            caller,
            then: Arc::default(),
        }
    }

    #[must_use]
    pub const fn caller(&self) -> &Caller {
        &self.caller
    }

    /// Says which part of the stream `C::Then` follows the result of this call of `C`. The
    /// listener begins to watch it when the result is on its way, with
    /// [`FrameService::watch`]. So what can be over by then must still have a state to give.
    pub fn follow<C: CallThen>(&self, part: &<C::Then as Watch>::Part) {
        let then = (C::Then::NUMBER, C::Then::write_part(part));
        *self.then.lock().unwrap_or_else(PoisonError::into_inner) = Some(then);
    }

    fn take(&self) -> Option<Then> {
        let mut then = self.then.lock().unwrap_or_else(PoisonError::into_inner);
        then.take()
    }
}

/// What a watch gives: the whole state now, and what comes after it, both as bodies. A daemon
/// gives [`States`].
///
/// Nothing may be lost between the two, so begin to listen for changes *before* reading the
/// state. A change that is in the state already may come once more.
pub struct Watched {
    state: Arc<Body>,
    changes: BoxStream<'static, Change>,
}

/// What follows the state.
#[derive(Debug)]
pub enum Change {
    /// The body of an event, see [`Watch::write_state`]. Give every watcher the same one.
    Event(Arc<Body>),
    /// The service itself has lost so many events. The reader gets `Missed` and then the
    /// whole state, as if it had been too slow.
    Lost(u64),
    /// It ends otherwise than by being done: the body of an `Ended`.
    Ended(Body),
}

impl Watched {
    /// `state` is the body of an event. When `changes` is at its end, what was watched has
    /// finished.
    pub fn new(
        state: impl Into<Arc<Body>>,
        changes: impl Stream<Item = Change> + Send + 'static,
    ) -> Self {
        Self {
            state: state.into(),
            changes: changes.boxed(),
        }
    }

    /// With the changes of a channel that all watchers share.
    pub fn following(state: impl Into<Arc<Body>>, changes: broadcast::Receiver<Arc<Body>>) -> Self {
        let changes = futures::stream::unfold(changes, |mut changes| async move {
            let change = match changes.recv().await {
                Ok(event) => Change::Event(event),
                Err(broadcast::error::RecvError::Lagged(count)) => Change::Lost(count),
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            Some((change, changes))
        });
        Self::new(state, changes)
    }
}

/// A number to find a line in the journal by, for [`Refused::Failed`]: write it there and give
/// it to the caller. They go up, and go on from the time when the daemon is started again.
#[must_use]
pub fn new_ticket() -> u64 {
    static LAST: LazyLock<AtomicU64> = LazyLock::new(|| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        AtomicU64::new(now.map_or(0, crate::abandoned::millis))
    });
    LAST.fetch_add(1, Ordering::Relaxed)
}

/// How much there may be, and how long it may take. The reasons are in
/// [the module](self).
#[derive(Debug, Clone)]
pub struct FrameLimits {
    pub connections: usize,
    /// The journal has a warning each time there are this many again.
    pub many_connections: usize,
    /// Calls at once, of all callers.
    pub calls: usize,
    /// Of one connection.
    pub watches: usize,
    /// Of all connections together.
    pub all_watches: usize,
    /// Of one watch.
    pub unsent_events: usize,
    /// Of one watch.
    pub unsent_event_bytes: usize,
    /// Of states and events, on one connection.
    pub unsent_bytes: usize,
    /// The same of all connections together.
    pub all_unsent_bytes: usize,
    /// Of requests in all, from their header until their work has ended. Small ones do not count.
    pub all_request_bytes: usize,
    /// Of answers in all that are not written. One connection may have half. Small ones do not
    /// count.
    pub all_answer_bytes: usize,
    /// Last frames that wait on one connection before its caller is not heard any more.
    pub unsent_ends: usize,
    /// Work that still runs although nobody waits for it.
    pub abandoned: usize,
    pub opening: Duration,
    /// For the body of a request, from its header to its end.
    pub request: Duration,
    /// For one frame.
    pub write: Duration,
    /// How much longer a caller may let the daemon wait than there is nothing for it.
    pub behind: Duration,
    /// For a service to give the whole state.
    pub state: Duration,
    /// For calls that are under way when the daemon goes away.
    pub closing: Duration,
    /// For [`FrameService::gone`], before the connection's place is free. It goes on after.
    pub cleanup: Duration,
}

impl Default for FrameLimits {
    fn default() -> Self {
        Self {
            connections: 512,
            many_connections: 64,
            calls: 64,
            watches: 64,
            all_watches: 1024,
            unsent_events: 16,
            unsent_event_bytes: 4 * 1024 * 1024,
            unsent_bytes: 128 * 1024 * 1024,
            all_unsent_bytes: 256 * 1024 * 1024,
            all_request_bytes: 192 * 1024 * 1024,
            all_answer_bytes: 192 * 1024 * 1024,
            unsent_ends: 128,
            abandoned: 64,
            opening: Duration::from_secs(5),
            request: Duration::from_secs(30),
            write: Duration::from_secs(5),
            behind: Duration::from_secs(30),
            state: Duration::from_secs(30),
            closing: Duration::from_secs(3),
            cleanup: Duration::from_secs(10),
        }
    }
}

impl FrameLimits {
    fn validate(&self) -> Result<()> {
        ensure!(
            [
                self.connections,
                self.many_connections,
                self.calls,
                self.watches,
                self.all_watches,
                self.unsent_events,
                self.unsent_bytes,
                self.all_unsent_bytes,
                self.all_request_bytes,
                self.all_answer_bytes,
                self.unsent_ends,
                self.abandoned,
            ]
            .iter()
            .all(|it| *it > 0)
                && [
                    self.opening,
                    self.request,
                    self.write,
                    self.behind,
                    self.state,
                    self.cleanup
                ]
                .iter()
                .all(|it| !it.is_zero()),
            "the limits of a socket must be more than nothing"
        );
        Ok(())
    }

    /// Whether all that a daemon declares is at most half of what there may be. What is larger
    /// would have to wait until nearly nothing else is there, and could wait for ever.
    fn have_room_for(&self, largest: Largest) -> Result<()> {
        let unsent = self.unsent_bytes.min(self.all_unsent_bytes);
        // It is kept as long as the watch, and there are limits for how many those are, and not for
        // their bytes.
        ensure!(
            largest.part as usize <= SMALL,
            "this daemon declares a part of a stream of {} bytes, and that may be at most {SMALL}",
            largest.part
        );
        for (what, declared, most, limit) in [
            (
                "request",
                largest.request,
                self.all_request_bytes,
                "all_request_bytes",
            ),
            (
                "answer",
                largest.answer,
                self.all_answer_bytes,
                "all_answer_bytes",
            ),
            ("state", largest.state, unsent, "unsent_bytes"),
        ] {
            ensure!(
                declared as usize <= most / 2,
                "this daemon declares a {what} of {declared} bytes, and that may be at most half \
                 of the {most} that there are for it (`FrameLimits::{limit}`)"
            );
        }
        Ok(())
    }
}

/// The socket of a daemon that speaks frames.
pub struct FrameListener(JsonlListener);

impl FrameListener {
    /// Makes `<name>.sock` in `runtime`, with the same care as [`JsonlListener::bind`].
    pub async fn bind(runtime: &Path, name: &str) -> Result<Self> {
        JsonlListener::bind(runtime, name).await.map(Self)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Serves until `stop`, and then until every connection has ended.
    /// An error at once when the daemon declares more than there can be room for.
    pub async fn serve<S: FrameService>(
        self,
        service: Arc<S>,
        limits: FrameLimits,
        stop: impl Future<Output = ()>,
    ) -> Result<()> {
        let JsonlListener {
            listener,
            uid,
            // Until the end: no other daemon begins before this one has ended.
            file: _file,
        } = self.0;
        let connections = Room::new(&limits);
        let stopping = watch::channel(false).0;
        let daemon = Arc::new(Daemon::new(service, limits)?);
        let mut tasks = JoinSet::new();
        let take = |stream: UnixStream, tasks: &mut JoinSet<()>| {
            // Before a byte is read, even in a private folder.
            if stream.peer_cred().ok().map(|it| it.uid()) != Some(uid) {
                tracing::warn!("a caller of another user was turned away");
                return;
            }
            let Some(place) = connections.enter() else {
                return;
            };
            let connection = connection::serve(daemon.clone(), stream, stopping.subscribe());
            tasks.spawn(async move {
                let _place = place;
                connection.await;
            });
        };
        let result = accept_until(&listener, stop, &mut tasks, take).await;
        // Whoever comes now is refused at once, and nobody waits to be let in.
        drop(listener);
        stopping.send_replace(true);
        while tasks.join_next().await.is_some() {}
        result
    }
}

/// Serves one connection that is there already, until its caller has left or `stop` is ready.
///
/// For a program that is started for one caller: by a socket unit with `Accept=yes`, or by
/// the caller itself with one end of a [`UnixStream::pair`]. Everything in [the
/// module](self) holds but the first rule: **who the caller is has not been looked at**. A
/// program that is started by a socket unit asks [`UnixStream::peer_cred`] before it calls
/// this.
///
/// Work that goes on after its caller has left is not waited for. A service that has such work
/// counts it itself, with `enter` of [`serve_tables!`](crate::serve_tables).
///
/// What all callers have together is counted in one process, so here it is a second limit of this
/// one caller. How many such programs there are at once is for who starts them: in a socket unit it
/// is `MaxConnections=`, and `MemoryMax=` in the unit of the program.
pub async fn serve_connection<S: FrameService>(
    stream: UnixStream,
    service: Arc<S>,
    limits: FrameLimits,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let daemon = Arc::new(Daemon::new(service, limits)?);
    let stopping = watch::channel(false).0;
    let serving = connection::serve(daemon, stream, stopping.subscribe());
    tokio::pin!(serving);
    tokio::select! {
        () = &mut serving => return Ok(()),
        () = stop => {}
    }
    stopping.send_replace(true);
    serving.await;
    Ok(())
}

/// What all connections of a listener share.
struct Daemon<S> {
    service: Arc<S>,
    limits: FrameLimits,
    places: Arc<Places>,
    shares: Shares,
    abandoned: Arc<AbandonedWork>,
}

impl<S: FrameService> Daemon<S> {
    /// An error when it declares more than there can be room for.
    fn new(service: Arc<S>, limits: FrameLimits) -> Result<Self> {
        limits.validate()?;
        limits.have_room_for(S::LARGEST)?;
        Ok(Self {
            service,
            places: Places::new(limits.calls),
            shares: Shares::new(&limits),
            abandoned: AbandonedWork::new(limits.abandoned),
            limits,
        })
    }
}

#[cfg(test)]
mod tests;
