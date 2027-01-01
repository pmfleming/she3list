//! What a panel uses of a daemon that speaks frames.

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::oneshot;
use shelllist_daemon_core::api::{Call, CallThen, CallTo, Daemon, Watch, WatchOf};
use shelllist_daemon_core::socket::{self, CannotWrite, Refused};

use crate::error::{AskError, NotSent};
use crate::framed::{Came, Framed, Most, Part, Then, Typed, Updates, Waiting};
use crate::inbox::{Inbox, Post};
use crate::machine::{CallId, Presence, SubId};
use crate::shared::{Listener as _, Shared};
use crate::{Asked, Handle, Limits, Presences, Subscription, link, runtime_dir};

/// Where the daemon `D` of this session listens. `None` without `XDG_RUNTIME_DIR`.
#[must_use]
pub fn frame_socket<D: Daemon>(_daemon: D) -> Option<PathBuf> {
    Some(runtime_dir()?.join(format!("{}.sock", D::SOCKET)))
}

/// One connection to one daemon that speaks frames. Clones share it; the daemons take few
/// connections, so one client is enough for all panels of a daemon.
///
/// It takes the methods and streams of the daemon `D` only. No method waits.
///
/// ```no_run
/// use std::time::Duration;
/// use client::{FrameClient, Limits, Update, frame_socket};
/// use sample_api::{SampleDaemon, lamp};
///
/// # async fn example(spawn: impl Fn(futures::future::BoxFuture<'static, ()>)) -> Option<()> {
/// let socket = frame_socket(SampleDaemon)?;
/// let (client, work) = FrameClient::new(SampleDaemon, socket, Limits::default());
/// // On any executor. Dropping it ends the client.
/// spawn(Box::pin(work));
///
/// println!("{:?}", client.call::<lamp::Get>(&(), Duration::from_secs(5)).await);
/// let mut lamp = client.watch::<lamp::Changed>(&());
/// while let Some(update) = lamp.next().await {
///     match update {
///         // The whole state is the next event after both.
///         Update::Began | Update::Missed(_) => {}
///         Update::Event(lamp) => println!("{lamp:?}"),
///         // `Why::Mismatch` among them: then the shell has to be started again.
///         Update::Away(why) => println!("the daemon is away: {why}"),
///         Update::Refused(error) => println!("no such stream: {error}"),
///     }
/// }
/// # Some(())
/// # }
/// ```
///
/// A method of another daemon does not compile:
///
/// ```compile_fail,E0277
/// # use std::time::Duration;
/// #[derive(Debug, Clone, Copy)]
/// struct Other;
/// impl client::api::Daemon for Other {
///     const OPENING: client::socket::Opening = sample_api::OPENING;
///     const SOCKET: &'static str = "other";
/// }
/// # fn ask(other: &client::FrameClient<Other>) {
/// let _ = other.call::<sample_api::lamp::Get>(&(), Duration::from_secs(5));
/// # }
/// ```
pub struct FrameClient<D> {
    handle: Arc<Handle<Framed>>,
    daemon: PhantomData<D>,
}

// By hand, because a derive would ask the same of `D`.
impl<D> Clone for FrameClient<D> {
    fn clone(&self) -> Self {
        Self {
            handle: self.handle.clone(),
            daemon: PhantomData,
        }
    }
}

impl<D: Daemon> fmt::Debug for FrameClient<D> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut it = formatter.debug_struct("FrameClient");
        it.field("daemon", &D::OPENING.name);
        it.field("presence", &self.presence()).finish()
    }
}

/// An answer, and what follows it.
type AskedThen<C> = (
    Asked<<C as Call>::Result, AskError<<C as Call>::Refused>>,
    Subscription<
        <<C as CallThen>::Then as Watch>::State,
        AskError<<<C as CallThen>::Then as Watch>::Refused>,
    >,
);

fn not_sent(error: CannotWrite) -> NotSent {
    match error {
        CannotWrite::TooLarge => NotSent::TooLarge,
        CannotWrite::Type => NotSent::Unwritable,
    }
}

impl<D: Daemon> FrameClient<D> {
    /// The client, and the work that it needs somebody to run, as for [`crate::Client::new`].
    pub fn new(
        _daemon: D,
        socket: impl Into<PathBuf>,
        limits: Limits,
    ) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let opening = D::OPENING;
        let shared = Arc::new(Shared::new(Framed { opening }, limits));
        let work = link::drive(shared.clone(), socket.into());
        let client = Self {
            handle: Arc::new(Handle(shared)),
            daemon: PhantomData,
        };
        (client, work)
    }

    fn shared(&self) -> &Shared<Framed> {
        &self.handle.0
    }

    /// Calls the method `C`. The request is on its way when this returns; the future is for
    /// the answer, which comes within `patience` in any case. Dropping it lets the request
    /// go: it is not sent if it still waits, and stopped if the daemon has it. What has begun
    /// there may go on all the same.
    ///
    /// A request is never sent twice.
    pub fn call<C: CallTo<D>>(
        &self,
        parameters: &C::Params,
        patience: Duration,
    ) -> Asked<C::Result, AskError<C::Refused>> {
        self.ask::<C>(parameters, patience, None)
    }

    /// Calls a method whose work goes on after its answer, and gives what follows besides the
    /// answer. That begins with a whole state and ends with the work. It also ends, with an
    /// [`crate::Update::Away`], when the daemon goes, and with an [`crate::Update::Missed`]
    /// when it is not read: watch the stream then.
    ///
    /// Nothing follows a call without a result. Dropping one of the two does not end the other,
    /// unless it is the answer that has not come yet.
    pub fn call_then<C: CallTo<D> + CallThen>(
        &self,
        parameters: &C::Params,
        patience: Duration,
    ) -> AskedThen<C> {
        let (sub, post) = self.updates::<C::Then>();
        let then = Then {
            sub,
            reader: Arc::new(Typed::<C::Then>(post.clone())),
            most: Most::of::<C::Then>(),
        };
        let asked = self.ask::<C>(parameters, patience, Some(then));
        (asked, self.subscription::<C::Then>(sub, post))
    }

    fn ask<C: Call>(
        &self,
        parameters: &C::Params,
        patience: Duration,
        then: Option<Then>,
    ) -> Asked<C::Result, AskError<C::Refused>> {
        let shared = self.shared();
        let id = CallId(shared.new_id());
        let (sender, answer) = oneshot::channel();
        match C::write_params(parameters) {
            Ok(body) => {
                let bytes = body.bytes().len();
                let done = Box::new(move |came| {
                    // Whoever asked may have gone.
                    let _ = sender.send(result::<C>(came));
                });
                let waiting = Waiting::new(C::NUMBER, C::MOST_ANSWER, body, then, done);
                shared.call(id, bytes, patience, waiting);
            }
            Err(error) => {
                let _ = sender.send(Err(AskError::NotSent(not_sent(error))));
                if let Some(then) = then {
                    then.reader.close();
                }
            }
        }
        Asked {
            answer,
            open: Some((self.handle.clone(), id)),
        }
    }

    /// Watches the stream `W`, and again whenever the daemon has come back. `part` says which
    /// part of it.
    ///
    /// Dropping the subscription ends it. The daemon can end it too: when what is watched is
    /// done, [`Subscription::next`] gives `None`.
    pub fn watch<W: WatchOf<D>>(
        &self,
        part: &W::Part,
    ) -> Subscription<W::State, AskError<W::Refused>> {
        let (sub, post) = self.updates::<W>();
        let reader = Typed::<W>(post.clone());
        match W::write_part(part) {
            Ok(body) => {
                let wanted = Arc::new(Part {
                    sub,
                    stream: W::NUMBER,
                    body: Arc::new(body),
                    most: Most::of::<W>(),
                });
                self.shared().subscribe(sub, wanted, Arc::new(reader));
            }
            Err(error) => {
                post.put(|it| it.refused(AskError::NotSent(not_sent(error))));
                reader.close();
            }
        }
        self.subscription::<W>(sub, post)
    }

    fn updates<W: Watch>(&self) -> (SubId, Updates<W>) {
        let shared = self.shared();
        let limits = shared.limits();
        let inbox = Inbox::new(limits.events, limits.event_bytes);
        (SubId(shared.new_id()), Arc::new(Post::new(inbox)))
    }

    fn subscription<W: Watch>(
        &self,
        id: SubId,
        post: Updates<W>,
    ) -> Subscription<W::State, AskError<W::Refused>> {
        Subscription {
            post,
            connection: self.handle.clone(),
            id,
        }
    }

    /// Whether the daemon is there, and can be used.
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

    /// Tries soon if the daemon is away, and not only after the pause: for a person who opens
    /// a panel or presses "Try again". Calling it often does no harm. It makes one attempt at
    /// a daemon of another build.
    pub fn hurry(&self) {
        self.shared().hurry();
    }
}

fn result<C: Call>(came: Came) -> Result<C::Result, AskError<C::Refused>> {
    match came {
        Came::Answer(body) => match C::read_answer(&body) {
            Ok(answer) => answer.map_err(AskError::Refused),
            Err(error) => {
                log::warn!("the answer of {} is of no use: {error}", C::NAME);
                Err(AskError::Unreadable(error))
            }
        },
        Came::TooLarge => Err(AskError::Refused(Refused::Unknown(
            socket::Unknown::TooLarge,
        ))),
        Came::Failed(failed) => Err(failed.into()),
    }
}
