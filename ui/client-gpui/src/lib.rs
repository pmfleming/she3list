//! Between a daemon's client and a panel.
//!
//! * [`FrameDaemon`] is the connection. The shell keeps one for each daemon, for as long as
//!   it lives, and all panels of that daemon share it.
//! * [`FrameLine`] is one panel's end of it, and what the panel's `Source` holds. It sends
//!   requests without waiting and turns what comes back into the panel's own news.
//!
//! A daemon that still speaks lines of JSON has a [`Daemon`] and a [`Line`] instead. They go
//! with the last of those daemons.
//!
//! Sockets and types are worked on in the background. On GPUI's thread runs only the function
//! that makes news of a finished value, and the panel that hears them.
//!
//! All four know their daemon as a type. A method of another daemon does not compile:
//!
//! ```compile_fail,E0277
//! # use std::time::Duration;
//! # fn ask(line: &client_gpui::FrameLine<sample_api::SampleDaemon, usize>) {
//! let wait = Duration::from_secs(5);
//! line.ask::<app_api::applications::Query>(&Default::default(), wait, |_| None);
//! # }
//! ```
//!
//! With the daemon that answers it, the same does:
//!
//! ```no_run
//! # use std::time::Duration;
//! # fn ask(line: &client_gpui::FrameLine<app_api::AppDaemon, usize>) {
//! let wait = Duration::from_secs(5);
//! line.ask::<app_api::applications::Query>(&Default::default(), wait, |_| None);
//! # }
//! ```
//!
//! `tests/frames.rs` is a whole panel to copy from, and `tests/source.rs` one on lines of
//! JSON.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use client::api::{self, CallThen, Watch, WatchOf};
use client::{
    AskError, Asked, CallTo, Client, Error, FrameClient, Limits, Options, Presence, Target, Update,
    WireError,
};
use futures::{FutureExt as _, Stream, StreamExt as _};
use gpui::{App, AsyncApp, Task};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// So many updates are given to a panel in a row,
const ROW: u32 = 32;
/// and then everybody else on GPUI's thread has this long. What comes meanwhile waits in
/// the subscription, which has a limit and says so.
const BREATH: Duration = Duration::from_millis(10);

/// The connection to one daemon that speaks lines of JSON. Dropping it ends the connection, and whoever still has
/// a [`Line`] is told that the client has stopped.
pub struct Daemon<T> {
    client: Client<T>,
    _work: Task<()>,
}

impl<T: Target> Daemon<T> {
    /// Connects in the background, now and whenever the daemon has gone.
    pub fn start(options: Options<T>, cx: &App) -> Self {
        let (client, work) = Client::new(options);
        Self {
            client,
            _work: cx.background_executor().spawn(work),
        }
    }

    /// For whoever wants more than a [`Line`] has.
    #[must_use]
    pub const fn client(&self) -> &Client<T> {
        &self.client
    }
}

/// One panel's end of a connection to the daemon `T`. `N` is the panel's own type for what
/// it is told.
///
/// Clones are the same line. When the last is dropped, its subscriptions end, its
/// requests are let go, and nothing is told any more.
pub struct Line<T: Target, N: 'static>(Rc<Inner<Client<T>, N>>);

impl<T: Target, N> Clone for Line<T, N> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Target, N: 'static> Line<T, N> {
    /// `tell` hands news to the panel. It is always called from GPUI's loop and never
    /// from within a method of the line, so it may update the panel's view.
    ///
    /// Give it a weak handle of the view: the view owns its source, and that the line.
    pub fn new(daemon: &Daemon<T>, tell: impl Fn(N, &mut App) + 'static, cx: &App) -> Self {
        Self(Inner::new(
            daemon.client.clone(),
            Rc::new(tell),
            cx.to_async(),
        ))
    }

    /// Calls the method `C`, and tells the panel what `news` makes of the result. That
    /// happens once and within `patience`, also when there is no daemon.
    ///
    /// Returns at once. If the daemon is away or too many requests wait, that comes as a
    /// result too.
    pub fn ask<C: CallTo<T>>(
        &self,
        params: &C::Params,
        patience: Duration,
        news: impl FnOnce(Result<C::Result, Error>) -> Option<N> + 'static,
    ) where
        C::Params: Serialize,
        C::Result: DeserializeOwned + Send + 'static,
    {
        let asked: Asked<C::Result> = self.0.client.call::<C>(params, patience);
        self.0.run(async move |line, cx| {
            let result = asked.await;
            tell(&line, cx, |_| news(result));
        });
    }

    /// Follows some streams for as long as the line lives. `read` is the function of the
    /// daemon's `api` crate that reads its events. `news` also gets the line, to ask for
    /// the state when an update calls for it.
    pub fn follow<E: Send + 'static>(
        &self,
        streams: &[&str],
        read: impl Fn(&str) -> Result<Option<E>, WireError> + Send + Sync + 'static,
        mut news: impl FnMut(&Self, Update<E>) -> Option<N> + 'static,
    ) {
        let updates = self.0.client.subscribe(streams, read);
        self.0.pass(updates, move |line, it| news(&Self(line), it));
    }

    /// Tells whether the daemon is there, now and whenever that changes. A panel with a
    /// subscription learns it from [`Update::Away`] and [`Update::Began`] and does not
    /// need this.
    pub fn presence(&self, mut news: impl FnMut(Presence) -> Option<N> + 'static) {
        let presences = self.0.client.presences();
        self.0.pass(presences, move |_, it| news(it));
    }

    /// Tries soon if the daemon is away: when the panel opens, or for "Try again".
    pub fn hurry(&self) {
        self.0.client.hurry();
    }
}

/// The connection to one daemon that speaks frames. Dropping it ends the connection, and
/// whoever still has a [`FrameLine`] is told that the client has stopped.
pub struct FrameDaemon<D> {
    client: FrameClient<D>,
    _work: Task<()>,
}

impl<D: api::Daemon> FrameDaemon<D> {
    /// Connects in the background, now and whenever the daemon has gone. The socket of the
    /// session is [`client::frame_socket`].
    pub fn start(daemon: D, socket: impl Into<PathBuf>, limits: Limits, cx: &App) -> Self {
        let (client, work) = FrameClient::new(daemon, socket, limits);
        Self {
            client,
            _work: cx.background_executor().spawn(work),
        }
    }

    /// For whoever wants more than a [`FrameLine`] has.
    #[must_use]
    pub const fn client(&self) -> &FrameClient<D> {
        &self.client
    }
}

/// One panel's end of a connection to the daemon `D`, which speaks frames. `N` is the
/// panel's own type for what it is told.
///
/// Clones are the same line. When the last is dropped, its watches end, its requests are let
/// go, and nothing is told any more. What a panel watches only while it is visible gets
/// [`another`](Self::another) line, which the panel drops when it is hidden: some daemons work
/// harder for as long as somebody watches.
pub struct FrameLine<D: api::Daemon, N: 'static>(Rc<Inner<FrameClient<D>, N>>);

impl<D: api::Daemon, N> Clone for FrameLine<D, N> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<D: api::Daemon, N: 'static> FrameLine<D, N> {
    /// As [`Line::new`]: `tell` hands news to the panel, always from GPUI's loop, and is
    /// given a weak handle of the view.
    pub fn new(daemon: &FrameDaemon<D>, tell: impl Fn(N, &mut App) + 'static, cx: &App) -> Self {
        Self(Inner::new(
            daemon.client.clone(),
            Rc::new(tell),
            cx.to_async(),
        ))
    }

    /// A second line to the same panel. It ends by itself, when its own last clone is dropped.
    #[must_use = "dropping it ends it"]
    pub fn another(&self) -> Self {
        let it = &self.0;
        Self(Inner::new(
            it.client.clone(),
            it.tell.clone(),
            it.cx.clone(),
        ))
    }

    /// Calls the method `C`, and tells the panel what `news` makes of the result. That
    /// happens once and within `patience`, also when there is no daemon.
    ///
    /// Returns at once. If the daemon is away or too many requests wait, that comes as a
    /// result too.
    pub fn ask<C: api::CallTo<D>>(
        &self,
        params: &C::Params,
        patience: Duration,
        news: impl FnOnce(Result<C::Result, AskError<C::Refused>>) -> Option<N> + 'static,
    ) {
        let asked = self.0.client.call::<C>(params, patience);
        self.0.run(async move |line, cx| {
            let result = asked.await;
            tell(&line, cx, |_| news(result));
        });
    }

    /// Calls a method whose work goes on after its answer. `news` hears the answer, and then
    /// `then` what follows: a whole state, and so on until the work has ended. After an answer
    /// without a result nothing follows.
    ///
    /// The line has to live for as long as the work shall go on: most daemons stop it with the
    /// connection, and nobody hears of it without the line.
    pub fn ask_then<C: api::CallTo<D> + CallThen>(
        &self,
        params: &C::Params,
        patience: Duration,
        news: impl FnOnce(Result<C::Result, AskError<C::Refused>>) -> Option<N> + 'static,
        mut then: impl FnMut(&Self, Following<C::Then>) -> Option<N> + 'static,
    ) {
        let (asked, updates) = self.0.client.call_then::<C>(params, patience);
        self.0.run(async move |line, cx| {
            let result = asked.await;
            tell(&line, cx, |_| news(result));
            pass(&line, cx, updates, |line, it| then(&Self(line), it)).await;
        });
    }

    /// Watches the stream `W` for as long as the line lives, or until the daemon has nothing
    /// more to say. `part` says which part of it. The whole state comes by itself after each
    /// [`Update::Began`] and each [`Update::Missed`].
    ///
    /// [`client::Why::Mismatch`] in [`Update::Away`] is a fault of the installation, and no
    /// waiting helps. [`client::Why::NotRunning`] is a daemon that may still come.
    pub fn watch<W: WatchOf<D>>(
        &self,
        part: &W::Part,
        mut news: impl FnMut(&Self, Following<W>) -> Option<N> + 'static,
    ) {
        let updates = self.0.client.watch::<W>(part);
        self.0.pass(updates, move |line, it| news(&Self(line), it));
    }

    /// Tells whether the daemon is there, now and whenever that changes. A panel with a watch
    /// learns it from [`Update::Away`] and [`Update::Began`] and does not need this.
    pub fn presence(&self, mut news: impl FnMut(Presence) -> Option<N> + 'static) {
        let presences = self.0.client.presences();
        self.0.pass(presences, move |_, it| news(it));
    }

    /// Tries soon if the daemon is away: when the panel opens, or for "Try again". It does
    /// nothing about a daemon of another build.
    pub fn hurry(&self) {
        self.0.client.hurry();
    }
}

/// What is heard of the stream `W`.
pub type Following<W> = Update<<W as Watch>::State, AskError<<W as Watch>::Refused>>;

type Tell<N> = Rc<dyn Fn(N, &mut App)>;

/// A line, whatever its client speaks.
struct Inner<C, N> {
    client: C,
    cx: AsyncApp,
    tell: Tell<N>,
    /// What is under way.
    tasks: RefCell<HashMap<u64, Task<()>>>,
    last: Cell<u64>,
}

impl<C: 'static, N: 'static> Inner<C, N> {
    fn new(client: C, tell: Tell<N>, cx: AsyncApp) -> Rc<Self> {
        Rc::new(Self {
            client,
            cx,
            tell,
            tasks: RefCell::default(),
            last: Cell::new(0),
        })
    }

    fn pass<U: 'static>(
        self: &Rc<Self>,
        updates: impl Stream<Item = U> + Unpin + 'static,
        news: impl FnMut(Rc<Self>, U) -> Option<N> + 'static,
    ) {
        self.run(async move |line, cx| pass(&line, cx, updates, news).await);
    }

    fn run(self: &Rc<Self>, work: impl AsyncFnOnce(Weak<Self>, &mut AsyncApp) + 'static) {
        let id = self.last.get() + 1;
        self.last.set(id);
        let line = Rc::downgrade(self);
        let task = self.cx.spawn(async move |cx| {
            work(line.clone(), cx).await;
            let done = line
                .upgrade()
                .and_then(|it| it.tasks.borrow_mut().remove(&id));
            drop(done);
        });
        // The task runs from GPUI's loop, so not before this.
        self.tasks.borrow_mut().insert(id, task);
    }
}

async fn pass<C: 'static, N: 'static, U>(
    line: &Weak<Inner<C, N>>,
    cx: &AsyncApp,
    mut updates: impl Stream<Item = U> + Unpin,
    mut news: impl FnMut(Rc<Inner<C, N>>, U) -> Option<N>,
) {
    let mut row = 0;
    loop {
        let update = match updates.next().now_or_never() {
            Some(update) => update,
            None => {
                row = 0;
                updates.next().await
            }
        };
        let Some(update) = update else { return };
        tell(line, cx, |line| news(line, update));
        row += 1;
        if row == ROW {
            row = 0;
            cx.background_executor().timer(BREATH).await;
        }
    }
}

fn tell<C: 'static, N: 'static>(
    line: &Weak<Inner<C, N>>,
    cx: &AsyncApp,
    news: impl FnOnce(Rc<Inner<C, N>>) -> Option<N>,
) {
    let Some(line) = line.upgrade() else {
        return;
    };
    if let Some(news) = news(line.clone()) {
        cx.update(|cx| (line.tell)(news, cx));
    }
}
