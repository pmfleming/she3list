//! The shell's side of a daemon's socket.
//!
//! One [`Client`] is one connection to one daemon. It sends typed requests, gives back
//! typed results or the daemon's own refusals, and holds subscriptions. When the daemon
//! goes, it says so, tries again, and asks for its subscriptions anew.
//!
//! ```no_run
//! use std::time::Duration;
//! use app_api::{AppDaemon, events::Event, methods::Revision, stream};
//! use client::{Client, Options, Update};
//!
//! # async fn example(spawn: impl Fn(futures::future::BoxFuture<'static, ()>)) -> Option<()> {
//! let (client, work) = Client::new(Options::session(AppDaemon)?);
//! // On any executor. Dropping it ends the client.
//! spawn(Box::pin(work));
//!
//! let mut changes = client.subscribe(&[stream::APPLICATIONS], Event::parse);
//! while let Some(update) = changes.next().await {
//!     match update {
//!         // Both mean: read the state anew.
//!         Update::Began | Update::Missed(_) => {
//!             let asked = client.call::<Revision>(&serde_json::json!({}), Duration::from_secs(5));
//!             println!("{:?}", asked.await);
//!         }
//!         Update::Event(event) => println!("{:?}", event.data),
//!         Update::Away(why) => println!("the daemon is away: {why}"),
//!         Update::Refused(error) => println!("no such stream: {error}"),
//!     }
//! }
//! # Some(())
//! # }
//! ```
//!
//! It works with every `api` crate: the methods made by `declare_api!`, the daemon as a
//! type ([`Target`]), and the function that reads its events.
//!
//! # Only the daemon's own methods
//!
//! A `Client<AppDaemon>` takes what the app daemon answers:
//!
//! ```
//! # use std::time::Duration;
//! # fn ask(apps: &client::Client<app_api::AppDaemon>) {
//! let wait = Duration::from_secs(5);
//! let _ = apps.call::<app_api::methods::Revision>(&serde_json::json!({}), wait);
//! # }
//! ```
//!
//! A method of the clipboard, with parameters that are right for it, does not compile there:
//!
//! ```compile_fail,E0277
//! # use std::time::Duration;
//! # fn ask(apps: &client::Client<app_api::AppDaemon>) {
//! let wait = Duration::from_secs(5);
//! let _ = apps.call::<clip_api::methods::HistoryRevision>(&serde_json::json!({}), wait);
//! # }
//! ```
//!
//! It is the daemon that is wrong there, and nothing else:
//!
//! ```
//! # use std::time::Duration;
//! # fn ask(clipboard: &client::Client<clip_api::ClipDaemon>) {
//! let wait = Duration::from_secs(5);
//! let _ = clipboard.call::<clip_api::methods::HistoryRevision>(&serde_json::json!({}), wait);
//! # }
//! ```
//!
//! # A daemon that speaks frames
//!
//! has a [`FrameClient`] instead. It does the same with the types of a declaration for the
//! binary socket, and nothing of it is JSON. What differs:
//!
//! * Both sides are the same build, or nothing is asked: [`Why::Mismatch`] says so, and the
//!   daemon is **not tried again** until another one listens there or
//!   [`FrameClient::hurry`] is called.
//! * The whole state comes by itself after each [`Update::Began`] and each
//!   [`Update::Missed`], as an [`Update::Event`].
//! * A request that is let go, or has no answer in time, is stopped.
//!
//! # How it is built
//!
//! `machine` decides everything about requests, subscriptions and pauses, `inbox` what
//! happens to events that nobody reads, and `lines` cuts bytes into messages. These
//! three know no socket, no clock and no executor, and are tested alone. `shared` joins
//! the machine with those who wait. What the messages are, `json` says for the one transport
//! and `framed` for the other; no other part knows both. `link` is the only part that touches
//! a socket. It uses `async-io`, which GPUI brings along: one thread waits for all sockets and timers
//! of the process, and any executor can run the task.
//!
//! No type of GPUI is here. The crate `client-gpui` connects the two.

mod error;
mod frame_client;
mod framed;
mod inbox;
mod json;
mod lines;
mod link;
mod machine;
mod shared;

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::channel::oneshot;
use futures::{FutureExt as _, Stream};
use serde::Serialize;
use serde::de::DeserializeOwned;
use shelllist_daemon_core::read_result;
pub use shelllist_daemon_core::{ApiError, ApiIdentity, Call, CallTo, Target, WireError};
/// What a declaration for the binary socket has.
pub use shelllist_daemon_core::{api, socket};

pub use error::{AskError, Error, NotSent, Unknown, Why};
pub use frame_client::{FrameClient, frame_socket};
pub use inbox::Update;
pub use machine::Presence;

use inbox::{Inbox, Post};
use json::{Json, Line, Reply, Typed, call_line};
use machine::{CallId, SubId};
use shared::{Shared, Watch, Wire, poll_update};

/// How much a client holds and how long it waits. The defaults fit the daemons.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Milliseconds in which a daemon that speaks frames has to say who it is. One that
    /// speaks lines of JSON never does.
    pub opening: u64,
    /// Requests that the daemon has at the same time. The daemons turn away what is
    /// above 8 for one connection. More of them wait here.
    pub in_flight: usize,
    /// Requests that wait. One more is answered [`NotSent::Busy`].
    pub waiting: usize,
    /// The same in bytes. A single request may be larger.
    pub waiting_bytes: usize,
    /// The longest request.
    pub request_bytes: usize,
    /// The longest line from the daemon. A longer one ends the connection.
    pub line_bytes: usize,
    /// Events of a subscription that wait for their reader. When there are more, all
    /// that wait become one [`Update::Missed`].
    pub events: usize,
    /// The same in bytes of their text. A single event may be larger.
    pub event_bytes: usize,
    /// Milliseconds before the first new attempt. It doubles each time.
    pub first_pause: u64,
    /// Milliseconds between attempts at the most.
    pub longest_pause: u64,
    /// Milliseconds a connection has to last for the pauses to start from the first.
    pub steady: u64,
    /// Milliseconds in which the daemon has to answer a subscription. Longer than the 30
    /// seconds after which a daemon gives up by itself.
    pub patience: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            opening: 10_000,
            in_flight: 8,
            waiting: 64,
            waiting_bytes: 4 * 1024 * 1024,
            request_bytes: shelllist_daemon_core::DEFAULT_JSONL_REQUEST_BYTES,
            line_bytes: 32 * 1024 * 1024,
            events: 256,
            event_bytes: 4 * 1024 * 1024,
            first_pause: 100,
            longest_pause: 10_000,
            steady: 10_000,
            patience: 35_000,
        }
    }
}

/// Which daemon, and where.
#[derive(Debug, Clone)]
pub struct Options<T> {
    daemon: PhantomData<T>,
    socket: PathBuf,
    limits: Limits,
}

impl<T: Target> Options<T> {
    /// The daemon of this session. `daemon` is its type in its `api` crate, such as
    /// `app_api::AppDaemon`. `None` without `XDG_RUNTIME_DIR`.
    #[must_use]
    pub fn session(daemon: T) -> Option<Self> {
        Some(Self::in_runtime_dir(daemon, &runtime_dir()?))
    }

    fn in_runtime_dir(daemon: T, runtime: &Path) -> Self {
        Self::new(daemon, socket_in::<T>(runtime))
    }

    /// A daemon that listens somewhere else, as in tests. For the one of the session,
    /// [`Options::session`] takes the socket from the type, so that the two always fit.
    #[must_use]
    pub fn new(_daemon: T, socket: impl Into<PathBuf>) -> Self {
        Self {
            daemon: PhantomData,
            socket: socket.into(),
            limits: Limits::default(),
        }
    }

    /// With other limits.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}

/// Where a daemon of this session listens. `None` without `XDG_RUNTIME_DIR`.
#[must_use]
pub fn session_socket<T: Target>(_daemon: T) -> Option<PathBuf> {
    Some(socket_in::<T>(&runtime_dir()?))
}

fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
}

fn socket_in<T: Target>(runtime: &Path) -> PathBuf {
    runtime.join(format!("{}.sock", T::SOCKET))
}

/// Shared by everything that needs the connection. When the last has gone, it ends.
struct Handle<W: Wire>(Arc<Shared<W>>);

impl<W: Wire> Drop for Handle<W> {
    fn drop(&mut self) {
        self.0.leave();
    }
}

/// What those who wait need of a connection, whatever is spoken there.
trait Connection: Send + Sync {
    fn let_go(&self, id: CallId);
    fn unsubscribe(&self, id: SubId);
    fn read_on(&self, id: SubId);
    fn unwatch(&self, id: u64);
}

impl<W: Wire> Connection for Handle<W> {
    fn let_go(&self, id: CallId) {
        self.0.let_go(id);
    }
    fn unsubscribe(&self, id: SubId) {
        self.0.unsubscribe(id);
    }
    fn read_on(&self, id: SubId) {
        self.0.read_on(id);
    }
    fn unwatch(&self, id: u64) {
        self.0.unwatch(id);
    }
}

/// One connection to one daemon. Clones share it; the daemons take few connections, so
/// one client is enough for all panels of a daemon.
///
/// It takes the methods of the daemon `T` only: another one does not compile.
///
/// No method waits.
#[derive(Clone)]
pub struct Client<T> {
    handle: Arc<Handle<Json>>,
    daemon: PhantomData<T>,
}

impl<T: Target> std::fmt::Debug for Client<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut it = formatter.debug_struct("Client");
        it.field("api", &self.shared().wire.api);
        it.field("presence", &self.presence()).finish()
    }
}

impl<T: Target> Client<T> {
    /// The client, and the work that it needs somebody to run: a future for a background
    /// executor. It connects at once and ends when the last clone, subscription and
    /// request have gone. If it is dropped before, the client has stopped, and says so
    /// to everybody.
    pub fn new(options: Options<T>) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let shared = Arc::new(Shared::new(Json { api: T::API }, options.limits));
        let work = link::drive(shared.clone(), options.socket);
        let client = Self {
            handle: Arc::new(Handle(shared)),
            daemon: PhantomData,
        };
        (client, work)
    }

    fn shared(&self) -> &Shared<Json> {
        &self.handle.0
    }

    /// Calls the method `C`. The request is on its way when this returns; the future is
    /// for the answer, which comes within `patience` in any case. Dropping it lets the
    /// request go: it is not sent if it still waits, but a daemon that has it already
    /// goes on with it.
    ///
    /// A request is never sent twice.
    pub fn call<C: CallTo<T>>(&self, params: &C::Params, patience: Duration) -> Asked<C::Result>
    where
        C::Params: Serialize,
        C::Result: DeserializeOwned + Send + 'static,
    {
        let shared = self.shared();
        let id = CallId(shared.new_id());
        let (sender, answer) = oneshot::channel();
        match call_line::<C>(id, params, shared.limits().request_bytes) {
            Ok(text) => {
                let api = shared.wire.api;
                let done = move |reply: Reply| {
                    let result =
                        reply.and_then(|it| read_result::<C>(api, it.get()).map_err(Error::from));
                    // Whoever asked may have gone.
                    let _ = sender.send(result);
                };
                let bytes = text.len();
                let done = Box::new(done);
                shared.call(id, bytes, patience, Line { text, done });
            }
            Err(why) => {
                let _ = sender.send(Err(Error::NotSent(why)));
            }
        }
        Asked {
            answer,
            open: Some((self.handle.clone(), id)),
        }
    }

    /// Subscribes to `streams`, and again whenever the daemon has come back. `read` is
    /// the function of the `api` crate that reads its events, such as
    /// `app_api::events::Event::parse`.
    ///
    /// Dropping the subscription ends it.
    pub fn subscribe<E: Send + 'static>(
        &self,
        streams: &[&str],
        read: impl Fn(&str) -> Result<Option<E>, WireError> + Send + Sync + 'static,
    ) -> Subscription<E> {
        let shared = self.shared();
        let id = SubId(shared.new_id());
        let limits = shared.limits();
        let post = Arc::new(Post::new(Inbox::new(limits.events, limits.event_bytes)));
        let reader = Typed {
            post: post.clone(),
            read,
        };
        let streams = streams.iter().map(|&it| it.into()).collect();
        shared.subscribe(id, streams, Arc::new(reader));
        Subscription {
            post,
            connection: self.handle.clone(),
            id,
        }
    }

    /// Whether the daemon is there.
    #[must_use]
    pub fn presence(&self) -> Presence {
        self.shared().presence()
    }

    /// The presence now, and whenever it changes. A slow reader gets the last only.
    pub fn presences(&self) -> Presences {
        let id = self.shared().new_id();
        Presences {
            watch: self.shared().watch(id),
            connection: self.handle.clone(),
            id,
        }
    }

    /// Tries soon if the daemon is away, and not only after the pause: for a person who
    /// opens a panel or presses "Try again". Calling it often does no harm.
    pub fn hurry(&self) {
        self.shared().hurry();
    }
}

/// The answer to a request, when it comes. See [`Client::call`]. `E` is why there can be
/// none.
#[must_use = "dropping it lets the request go"]
pub struct Asked<R, E = Error> {
    answer: oneshot::Receiver<Result<R, E>>,
    open: Option<(Arc<dyn Connection>, CallId)>,
}

impl<R, E: From<Unknown>> Future for Asked<R, E> {
    type Output = Result<R, E>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.answer.poll_unpin(cx).map(|answer| {
            self.open = None;
            // Without an answer only if reading it has panicked.
            answer.unwrap_or_else(|_| Err(Unknown::Stopped.into()))
        })
    }
}

impl<R, E> Drop for Asked<R, E> {
    fn drop(&mut self) {
        if let Some((connection, id)) = self.open.take() {
            connection.let_go(id);
        }
    }
}

/// The events of some streams. See [`Client::subscribe`]. `R` is how a refusal is told.
#[must_use = "dropping it ends the subscription"]
pub struct Subscription<E, R = Error> {
    post: Arc<Post<Inbox<E, R>>>,
    connection: Arc<dyn Connection>,
    id: SubId,
}

impl<E, R> Subscription<E, R> {
    /// The next update. `None` when the client has stopped, or the daemon has nothing more to
    /// say. Nothing is lost if the future is dropped.
    pub async fn next(&mut self) -> Option<Update<E, R>> {
        std::future::poll_fn(|cx| self.poll_update(cx)).await
    }

    fn poll_update(&self, cx: &mut Context<'_>) -> Poll<Option<Update<E, R>>> {
        let update = poll_update(&self.post, cx);
        if let Poll::Ready(Some(Update::Missed(_))) = &update {
            self.connection.read_on(self.id);
        }
        update
    }
}

impl<E, R> Stream for Subscription<E, R> {
    type Item = Update<E, R>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.poll_update(cx)
    }
}

impl<E, R> Drop for Subscription<E, R> {
    fn drop(&mut self) {
        self.connection.unsubscribe(self.id);
    }
}

/// See [`Client::presences`].
#[must_use]
pub struct Presences {
    watch: Arc<Watch>,
    connection: Arc<dyn Connection>,
    id: u64,
}

impl Presences {
    /// The next presence. `None` when the client has stopped.
    pub async fn next(&mut self) -> Option<Presence> {
        std::future::poll_fn(|cx| self.watch.poll(cx, Option::take)).await
    }
}

impl Stream for Presences {
    type Item = Presence;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.watch.poll(cx, Option::take)
    }
}

impl Drop for Presences {
    fn drop(&mut self) {
        self.connection.unwatch(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::{Options, Path, PathBuf, Target};
    use app_api::AppDaemon;
    use bar_api::{ActivityDaemon, BarDaemon, CompositorDaemon, NotificationDaemon, PowerDaemon};
    use clip_api::ClipDaemon;

    fn socket(daemon: impl Target) -> PathBuf {
        Options::in_runtime_dir(daemon, Path::new("/runtime")).socket
    }

    #[test]
    fn every_daemon_says_where_its_socket_is() {
        for (socket, name) in [
            (socket(AppDaemon), "app-daemon"),
            (socket(ClipDaemon), "clip-daemon"),
            (socket(BarDaemon), "bar-daemon"),
            (socket(NotificationDaemon), "notification-daemon"),
            (socket(PowerDaemon), "power-daemon"),
            (socket(CompositorDaemon), "compositor-daemon"),
            (socket(ActivityDaemon), "activity-daemon"),
        ] {
            assert_eq!(socket, Path::new(&format!("/runtime/{name}.sock")));
        }
    }
}
