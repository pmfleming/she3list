//! Between a daemon's [`Client`] and a panel.
//!
//! * [`Daemon`] is the connection. The shell keeps one for each daemon, for as long as it
//!   lives, and all panels of that daemon share it.
//! * [`Line`] is one panel's end of it, and what the panel's `Source` holds. It sends
//!   requests without waiting and turns what comes back into the panel's own news.
//!
//! Sockets, JSON and types are worked on in the background. On GPUI's thread runs only
//! the function that makes news of a finished value, and the panel that hears them.
//!
//! Both know their daemon as a type. A method of another daemon does not compile:
//!
//! ```compile_fail,E0277
//! # use std::time::Duration;
//! # fn ask(line: &client_gpui::Line<app_api::AppDaemon, u64>) {
//! let wait = Duration::from_secs(5);
//! line.ask::<clip_api::methods::HistoryRevision>(&serde_json::json!({}), wait, |_| None);
//! # }
//! ```
//!
//! With the daemon that answers it, the same does:
//!
//! ```no_run
//! # use std::time::Duration;
//! # fn ask(line: &client_gpui::Line<clip_api::ClipDaemon, u64>) {
//! let wait = Duration::from_secs(5);
//! line.ask::<clip_api::methods::HistoryRevision>(&serde_json::json!({}), wait, |_| None);
//! # }
//! ```
//!
//! `tests/source.rs` is a whole panel to copy from.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use client::{Asked, CallTo, Client, Error, Options, Presence, Target, Update, WireError};
use futures::{FutureExt as _, Stream, StreamExt as _};
use gpui::{App, AsyncApp, Task};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// So many updates are given to a panel in a row,
const ROW: u32 = 32;
/// and then everybody else on GPUI's thread has this long. What comes meanwhile waits in
/// the subscription, which has a limit and says so.
const BREATH: Duration = Duration::from_millis(10);

/// The connection to one daemon. Dropping it ends the connection, and whoever still has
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
pub struct Line<T: Target, N: 'static>(Rc<Inner<T, N>>);

type Tell<N> = Box<dyn Fn(N, &mut App)>;

struct Inner<T, N> {
    client: Client<T>,
    cx: AsyncApp,
    tell: Tell<N>,
    /// What is under way.
    tasks: RefCell<HashMap<u64, Task<()>>>,
    last: Cell<u64>,
}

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
        Self(Rc::new(Inner {
            client: daemon.client.clone(),
            cx: cx.to_async(),
            tell: Box::new(tell),
            tasks: RefCell::default(),
            last: Cell::new(0),
        }))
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
        self.run(async move |line, cx| {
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
        news: impl FnMut(&Self, Update<E>) -> Option<N> + 'static,
    ) {
        self.pass(self.0.client.subscribe(streams, read), news);
    }

    /// Tells whether the daemon is there, now and whenever that changes. A panel with a
    /// subscription learns it from [`Update::Away`] and [`Update::Began`] and does not
    /// need this.
    pub fn presence(&self, mut news: impl FnMut(Presence) -> Option<N> + 'static) {
        self.pass(self.0.client.presences(), move |_, it| news(it));
    }

    /// Tries soon if the daemon is away: when the panel opens, or for "Try again".
    pub fn hurry(&self) {
        self.0.client.hurry();
    }

    fn pass<U: 'static>(
        &self,
        mut updates: impl Stream<Item = U> + Unpin + 'static,
        mut news: impl FnMut(&Self, U) -> Option<N> + 'static,
    ) {
        self.run(async move |line, cx| {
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
                tell(&line, cx, |line| news(line, update));
                row += 1;
                if row == ROW {
                    row = 0;
                    cx.background_executor().timer(BREATH).await;
                }
            }
        });
    }

    fn run(&self, work: impl AsyncFnOnce(Weak<Inner<T, N>>, &mut AsyncApp) + 'static) {
        let inner = &self.0;
        let id = inner.last.get() + 1;
        inner.last.set(id);
        let line = Rc::downgrade(inner);
        let task = inner.cx.spawn(async move |cx| {
            work(line.clone(), cx).await;
            let done = line
                .upgrade()
                .and_then(|it| it.tasks.borrow_mut().remove(&id));
            drop(done);
        });
        // The task runs from GPUI's loop, so not before this.
        inner.tasks.borrow_mut().insert(id, task);
    }
}

fn tell<T: Target, N: 'static>(
    line: &Weak<Inner<T, N>>,
    cx: &AsyncApp,
    news: impl FnOnce(&Line<T, N>) -> Option<N>,
) {
    let Some(line) = line.upgrade().map(Line) else {
        return;
    };
    if let Some(news) = news(&line) {
        cx.update(|cx| (line.0.tell)(news, cx));
    }
}
