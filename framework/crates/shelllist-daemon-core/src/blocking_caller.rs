//! A caller for command lines: one thing at a time, and the thread waits for it.
//!
//! It is the smallest of the three users of [`socket`](crate::socket), and uses nothing but
//! the standard library. The shell has its own in `ui/client`, which never waits.
//!
//! ```no_run
//! # use shelllist_daemon_core::{api::Daemon, declare_api, socket::{ApiName, Fingerprint, Opening}};
//! # #[derive(Debug, Clone, Copy)]
//! # pub struct LampDaemon;
//! # impl Daemon for LampDaemon {
//! #     const OPENING: Opening = Opening {
//! #         name: ApiName::new("lamp"),
//! #         fingerprint: Fingerprint::from_bytes([0; 32]),
//! #     };
//! #     const SOCKET: &'static str = "lamp";
//! # }
//! # mod lamp {
//! #     shelllist_daemon_core::declare_api! {
//! #         on: socket; daemons: [super::LampDaemon]; table: 0;
//! #         methods { Dim { name: "dim", params: u8, result: bool, handler: dim, example: 1, } }
//! #         streams { Changed { name: "changed", state: u8, handler: changed, example: 1, } }
//! #     }
//! # }
//! use std::{ops::ControlFlow, path::Path, time::Duration};
//! use shelllist_daemon_core::BlockingCaller;
//!
//! # fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let patience = Duration::from_secs(5);
//! let socket = Path::new("/run/user/1000/lamp.sock");
//! let mut daemon = BlockingCaller::connect(LampDaemon, socket, patience)?;
//! println!("{}", daemon.call::<lamp::Dim>(&20, patience)?);
//! let end = daemon.watch::<lamp::Changed>(&(), patience, |event| {
//!     println!("{event:?}");
//!     ControlFlow::Continue(())
//! })?;
//! println!("{end:?}");
//! # Ok(())
//! # }
//! # fn main() {}
//! ```
//!
//! # What it decides
//!
//! - It takes the methods and streams of its daemon only. Another one does not compile.
//! - It never tries again, neither the connection nor a call. Whoever typed the command
//!   decides that.
//! - A daemon of another build is [`CannotConnect::Mismatch`], and nothing was asked of it.
//! - The daemon has to send its opening, and a call its answer, within the time given. A
//!   watch has to send its first event in that time, and may then be silent for ever.
//! - When a call has no answer, the error says whether anything can have happened, see
//!   [`NoAnswer::nothing_happened`].
//! - An answer over its limit is not kept, and counts as [`Unknown::TooLarge`]. An event
//!   over its limit counts as one that was missed.
//! - A method whose work goes on after its answer is called with [`BlockingCaller::call_then`],
//!   and what follows is read like a watch. With [`BlockingCaller::call`] it is not heard.
//! - A watch that its reader ends is stopped, and its last frame is waited for. One that is
//!   silent is ended from another thread, with [`BlockingCaller::hang_up`].
//! - Its connection is of no use after an error other than a refusal, and says so again.
use std::{
    collections::VecDeque,
    error, fmt,
    io::{self, ErrorKind, Read as _, Write as _},
    marker::PhantomData,
    net::Shutdown,
    ops::ControlFlow,
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

use crate::{
    ReadBuffer,
    api::{Call, CallThen, CallTo, Daemon, Watch, WatchOf},
    socket::{
        Arrived, BadFrame, Body, CannotRead, CannotWrite, Ended, Event, FrameReader, FromDaemon,
        Header as _, Mismatch, OPENING_BYTES, Opening, Outgoing, Refused, Unknown,
    },
};

/// Why there is no daemon to talk to. Nothing was asked of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotConnect {
    /// Nobody listens at the socket.
    NotRunning,
    /// Somebody else speaks there, or another build of the same daemon.
    Mismatch(Mismatch),
    /// It took the connection and did not say who it is. A daemon that speaks lines of JSON
    /// does that.
    Silent,
    /// It took the connection and ended it. It does that when it has too many.
    Closed,
    Failed(ErrorKind),
}

impl fmt::Display for CannotConnect {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => formatter.write_str("the daemon is not running"),
            Self::Mismatch(Mismatch::OtherBuild) => {
                formatter.write_str("the daemon is from another build")
            }
            Self::Mismatch(mismatch) => write!(formatter, "the daemon is another one: {mismatch}"),
            Self::Silent => formatter.write_str("the daemon does not say who it is"),
            Self::Closed => formatter.write_str("the daemon closed the connection"),
            Self::Failed(kind) => write!(formatter, "the daemon cannot be reached: {kind}"),
        }
    }
}

impl error::Error for CannotConnect {}

/// Why there is no answer, or no more events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoAnswer<E> {
    /// The parameters are larger than the limit, or cannot be written. Nothing was sent.
    Unwritable(CannotWrite),
    /// The daemon says why.
    Refused(Refused<E>),
    /// It did not come in time.
    Late,
    /// The connection ended first.
    Closed,
    /// What came are no frames.
    BadFrame(BadFrame),
    /// What came is no value of the type.
    Unreadable(CannotRead),
    Failed(ErrorKind),
}

impl<E> NoAnswer<E> {
    /// Whether the daemon certainly did nothing. Otherwise read the state before anything
    /// is repeated.
    #[must_use]
    pub const fn nothing_happened(&self) -> bool {
        match self {
            Self::Unwritable(_) => true,
            Self::Refused(refused) => refused.nothing_happened(),
            _ => false,
        }
    }
}

impl<E: fmt::Debug> fmt::Display for NoAnswer<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unwritable(error) => write!(formatter, "not sent: {error}"),
            Self::Refused(refused) => write!(formatter, "refused: {refused:?}"),
            Self::Late => formatter.write_str("no answer in time"),
            Self::Closed => formatter.write_str("the daemon closed the connection"),
            Self::BadFrame(error) => error.fmt(formatter),
            Self::Unreadable(error) => error.fmt(formatter),
            Self::Failed(kind) => write!(formatter, "the connection broke: {kind}"),
        }
    }
}

impl<E: fmt::Debug> error::Error for NoAnswer<E> {}

/// Why nothing more comes, whatever was asked for.
#[derive(Debug, Clone, Copy)]
enum Over {
    Late,
    Closed,
    BadFrame(BadFrame),
    Failed(ErrorKind),
}

impl<E> From<Over> for NoAnswer<E> {
    fn from(over: Over) -> Self {
        match over {
            Over::Late => Self::Late,
            Over::Closed => Self::Closed,
            Over::BadFrame(error) => Self::BadFrame(error),
            Over::Failed(kind) => Self::Failed(kind),
        }
    }
}

impl From<io::Error> for Over {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Self::Late,
            ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => {
                Self::Closed
            }
            kind => Self::Failed(kind),
        }
    }
}

/// What came for the number that is open. `None` is a body over its limit.
type Came = (FromDaemon, Option<Body>);

/// The most bytes of what may come for a number. `None`: nobody reads that kind.
#[derive(Clone, Copy)]
struct Most {
    answer: Option<u32>,
    event: Option<u32>,
    ended: Option<u32>,
}

impl Most {
    const fn of_call<C: Call>() -> Self {
        Self {
            answer: Some(C::MOST_ANSWER),
            event: None,
            ended: None,
        }
    }

    const fn of_watch<W: Watch>() -> Self {
        Self {
            answer: None,
            event: Some(W::MOST_EVENT),
            ended: Some(W::MOST_ENDED),
        }
    }

    const fn of(self, header: &FromDaemon) -> Option<u32> {
        match header {
            FromDaemon::Answer { .. } => self.answer,
            FromDaemon::Event { .. } => self.event,
            FromDaemon::Ended { .. } => self.ended,
        }
    }
}

/// One connection to the daemon `D`. What it decides is in [the module](self).
pub struct BlockingCaller<D> {
    daemon: PhantomData<D>,
    stream: UnixStream,
    buffer: ReadBuffer,
    frames: FrameReader<FromDaemon>,
    /// Several frames can come with one read.
    came: VecDeque<Came>,
    last: u64,
    over: Option<Over>,
}

/// Ends the connection of a [`BlockingCaller`] when it is dropped, in whatever thread. What the
/// caller waits for then is [`NoAnswer::Closed`]. See [`BlockingCaller::hang_up`].
#[derive(Debug)]
#[must_use = "the connection ends when this is dropped"]
pub struct HangUp(UnixStream);

impl Drop for HangUp {
    fn drop(&mut self) {
        // It may have ended already.
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// What follows the answer of a method whose work goes on. See [`BlockingCaller::call_then`].
#[must_use = "what follows is not heard without it"]
pub struct Following<'a, D, W> {
    caller: &'a mut BlockingCaller<D>,
    number: u64,
    patience: Duration,
    stream: PhantomData<W>,
}

impl<D: Daemon, W: Watch> Following<'_, D, W> {
    /// As [`BlockingCaller::watch`].
    pub fn watch(
        self,
        each: impl FnMut(Event<W::State>) -> ControlFlow<()>,
    ) -> Result<Ended<W::Refused>, NoAnswer<W::Refused>> {
        self.caller.follow::<W>(self.number, self.patience, each)
    }
}

impl<D: Daemon> BlockingCaller<D> {
    /// Connects, and makes sure that the other side is the same build of the same api.
    pub fn connect(daemon: D, socket: &Path, patience: Duration) -> Result<Self, CannotConnect> {
        let stream = UnixStream::connect(socket).map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => CannotConnect::NotRunning,
            kind => CannotConnect::Failed(kind),
        })?;
        Self::over(daemon, stream, patience)
    }

    /// The same with a connection that is there already: to a program that this one has
    /// started, or to somebody else's, whose user id was looked at first.
    pub fn over(_daemon: D, stream: UnixStream, patience: Duration) -> Result<Self, CannotConnect> {
        let opening = &D::OPENING;
        let mut caller = Self {
            daemon: PhantomData,
            stream,
            buffer: ReadBuffer::default(),
            frames: FrameReader::new(),
            came: VecDeque::new(),
            last: 0,
            over: None,
        };
        let theirs = caller
            .exchange(opening, Instant::now() + patience)
            .map_err(|over| match over {
                Over::Late => CannotConnect::Silent,
                Over::Failed(kind) => CannotConnect::Failed(kind),
                Over::Closed | Over::BadFrame(_) => CannotConnect::Closed,
            })?;
        opening.check(&theirs).map_err(CannotConnect::Mismatch)?;
        Ok(caller)
    }

    fn exchange(&mut self, opening: &Opening, until: Instant) -> Result<[u8; OPENING_BYTES], Over> {
        // A side that closes at once can still have sent its own block.
        let sent = self.stream.write_all(&opening.encode());
        let mut theirs = [0; OPENING_BYTES];
        let mut filled = 0;
        while filled < OPENING_BYTES {
            self.wait_until(Some(until))?;
            match self.stream.read(&mut theirs[filled..]) {
                Ok(0) => return Err(Over::Closed),
                Ok(count) => filled += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        // Whoever closed for a mismatch has said so with its block.
        if opening.check(&theirs).is_ok() {
            sent?;
        }
        Ok(theirs)
    }

    /// For the thread that decides when the one that waits here has waited enough.
    pub fn hang_up(&self) -> io::Result<HangUp> {
        self.stream.try_clone().map(HangUp)
    }

    /// Calls a method and waits for its answer.
    pub fn call<C: CallTo<D>>(
        &mut self,
        parameters: &C::Params,
        patience: Duration,
    ) -> Result<C::Result, NoAnswer<C::Refused>> {
        self.ask::<C>(parameters, patience, Most::of_call::<C>())
            .map(|(result, _)| result)
    }

    /// Calls a method whose work goes on after its answer, and gives what follows besides the
    /// result. After a refusal nothing follows.
    #[allow(clippy::type_complexity, reason = "two types of one method")]
    pub fn call_then<C: CallTo<D> + CallThen>(
        &mut self,
        parameters: &C::Params,
        patience: Duration,
    ) -> Result<(C::Result, Following<'_, D, C::Then>), NoAnswer<C::Refused>> {
        // Both, because what follows can come with the same read as the answer.
        let most = Most {
            answer: Some(C::MOST_ANSWER),
            ..Most::of_watch::<C::Then>()
        };
        let (result, number) = self.ask::<C>(parameters, patience, most)?;
        let following = Following {
            caller: self,
            number,
            patience,
            stream: PhantomData,
        };
        Ok((result, following))
    }

    fn ask<C: Call>(
        &mut self,
        parameters: &C::Params,
        patience: Duration,
        most: Most,
    ) -> Result<(C::Result, u64), NoAnswer<C::Refused>> {
        let until = Instant::now() + patience;
        let body = C::write_params(parameters).map_err(NoAnswer::Unwritable)?;
        let number = self.next_number();
        self.send(Outgoing::call(number, C::NUMBER, body), Some(until))?;
        loop {
            match self.next(number, most, Some(until))? {
                (FromDaemon::Answer { .. }, Some(body)) => {
                    let answer = C::read_answer(&body).map_err(NoAnswer::Unreadable)?;
                    let result = answer.map_err(NoAnswer::Refused)?;
                    return Ok((result, number));
                }
                (FromDaemon::Answer { .. }, None) => {
                    return Err(NoAnswer::Refused(Refused::Unknown(Unknown::TooLarge)));
                }
                _ => {}
            }
        }
    }

    /// Watches until the daemon ends it or `each` gives `Break`. It gives how it ended.
    pub fn watch<W: WatchOf<D>>(
        &mut self,
        part: &W::Part,
        patience: Duration,
        each: impl FnMut(Event<W::State>) -> ControlFlow<()>,
    ) -> Result<Ended<W::Refused>, NoAnswer<W::Refused>> {
        let body = W::write_part(part).map_err(NoAnswer::Unwritable)?;
        let number = self.next_number();
        let until = Some(Instant::now() + patience);
        self.send(Outgoing::watch(number, W::NUMBER, body), until)?;
        self.follow::<W>(number, patience, each)
    }

    fn follow<W: Watch>(
        &mut self,
        number: u64,
        patience: Duration,
        mut each: impl FnMut(Event<W::State>) -> ControlFlow<()>,
    ) -> Result<Ended<W::Refused>, NoAnswer<W::Refused>> {
        let mut until = Some(Instant::now() + patience);
        let mut stopped = false;
        loop {
            let event = match self.next(number, Most::of_watch::<W>(), until)? {
                (FromDaemon::Ended { .. }, Some(body)) => {
                    return W::read_ended(&body).map_err(NoAnswer::Unreadable);
                }
                (FromDaemon::Ended { .. }, None) => {
                    return Ok(Ended::Refused(Refused::Unknown(Unknown::TooLarge)));
                }
                (FromDaemon::Event { .. }, Some(body)) => {
                    W::read_event(&body).map_err(NoAnswer::Unreadable)?
                }
                (FromDaemon::Event { .. }, None) => Event::Missed(1),
                (FromDaemon::Answer { .. }, _) => continue,
            };
            if stopped {
                continue;
            }
            until = None;
            if each(event).is_break() {
                stopped = true;
                until = Some(Instant::now() + patience);
                self.send(Outgoing::stop(number), until)?;
            }
        }
    }

    /// Numbers go up: a daemon takes no other.
    const fn next_number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn send(&mut self, mut frame: Outgoing, until: Option<Instant>) -> Result<(), Over> {
        self.alive()?;
        while !frame.is_done() {
            let result = self.wait_until(until).and_then(|()| {
                let [head, body] = frame.parts();
                let part = if head.is_empty() { body } else { head };
                match self.stream.write(part) {
                    Ok(0) => Err(Over::Closed),
                    Ok(count) => Ok(count),
                    Err(error) if error.kind() == ErrorKind::Interrupted => Ok(0),
                    Err(error) => Err(error.into()),
                }
            });
            match result {
                Ok(count) => frame.advance(count),
                // Half a frame was sent, so no other can follow.
                Err(over) => return Err(self.end(over)),
            }
        }
        Ok(())
    }

    /// The next frame of `number`. What comes for others is from calls that were given up.
    fn next(&mut self, number: u64, most: Most, until: Option<Instant>) -> Result<Came, Over> {
        loop {
            while let Some(came) = self.came.pop_front() {
                if came.0.number() == number {
                    return Ok(came);
                }
            }
            self.alive()?;
            self.wait_until(until)?;
            let count = match self.stream.read(self.buffer.space()) {
                Ok(0) => {
                    let end = self
                        .frames
                        .finish()
                        .map_or_else(Over::BadFrame, |()| Over::Closed);
                    return Err(self.end(end));
                }
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => match Over::from(error) {
                    Over::Late => return Err(Over::Late),
                    over => return Err(self.end(over)),
                },
            };
            let (frames, came) = (&mut self.frames, &mut self.came);
            let read = self.buffer.take(count, |mut bytes| {
                let limit =
                    |header: &FromDaemon| most.of(header).filter(|_| header.number() == number);
                while let Some(arrived) = frames.feed(&mut bytes, limit)? {
                    match arrived {
                        Arrived::Frame { header, body } => came.push_back((header, Some(body))),
                        Arrived::TooLarge { header, .. } => came.push_back((header, None)),
                        Arrived::Unexpected { .. } => {}
                    }
                }
                Ok(())
            });
            read.map_err(|error| self.end(Over::BadFrame(error)))?;
        }
    }

    fn alive(&self) -> Result<(), Over> {
        self.over.map_or(Ok(()), Err)
    }

    const fn end(&mut self, over: Over) -> Over {
        self.over = Some(over);
        over
    }

    /// Sets how long the next read or write may take.
    fn wait_until(&self, until: Option<Instant>) -> Result<(), Over> {
        let left = match until {
            None => None,
            Some(until) => match until.checked_duration_since(Instant::now()) {
                None | Some(Duration::ZERO) => return Err(Over::Late),
                left => left,
            },
        };
        self.stream.set_read_timeout(left)?;
        self.stream.set_write_timeout(left)?;
        Ok(())
    }
}
