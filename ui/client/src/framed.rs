//! Frames on a connection: what goes into them, and who is behind the numbers in them. The
//! other transport is `json`.
//!
//! # What it decides
//!
//! * **Both sides say who they are first**, and the daemon has [`Limits::opening`] for it. A
//!   mismatch ends the attempt with [`Why::Mismatch`], and nothing was asked. The log has it
//!   once for each daemon that it is, with the fingerprints of both.
//! * **Numbers go up** on every connection, as the daemon wants it. A number is given when its
//!   frame is written, not before.
//! * **A request that nobody waits for is stopped.** What has begun may go on all the same.
//! * **What nobody reads is not kept.** The limit of a frame is asked before its body comes, and
//!   for a number that was given up there is none.
//! * **A slow reader** is told of it once. Its watch is stopped, and begins anew when it has
//!   read that, so a reader that stays away costs the daemon nothing.
//! * An event that is too large or no value of its type is a fault of a build. The watch is
//!   stopped, its reader is told, and it is asked for again after a pause that grows.
//! * The end of a watch that is only the end of the daemon is not told: that it is away
//!   follows. An end without more to come closes the subscription.
//! * **Events for a number that is over** come from a method whose work goes on, called by
//!   somebody who did not ask for that. They are stopped. A frame for a number that was never
//!   used ends the connection.

use std::collections::HashMap;
use std::io::{self, IoSlice};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_io::{Async, Timer};
use futures::{AsyncReadExt as _, AsyncWriteExt as _};
use futures_lite::future::or;
use shelllist_daemon_core::api::Watch;
use shelllist_daemon_core::socket::{
    Arrived, Body, CannotRead, Ended, Event, FrameReader, FromDaemon, Header as _, Mismatch,
    NotDone, OPENING_BYTES, Opening, Outgoing, Refused, Unknown,
};

use crate::Limits;
use crate::error::{AskError, Failed, Why};
use crate::inbox::{Inbox, Post};
use crate::link::broken;
use crate::machine::{CallId, ControlId, Request, SubId};
use crate::shared::{Listener, Pending, Shared, State, Wire};

/// A daemon that speaks frames.
pub(crate) struct Framed {
    opening: Opening,
    /// The last mismatch that the log has.
    told: Mutex<Option<[u8; OPENING_BYTES]>>,
}

impl Framed {
    pub(crate) const fn new(opening: Opening) -> Self {
        Self {
            opening,
            told: Mutex::new(None),
        }
    }

    /// Waiting does not help, so somebody has to know.
    fn tell(&self, mismatch: Mismatch, theirs: [u8; OPENING_BYTES]) {
        let before = (self.told.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .replace(theirs);
        if before == Some(theirs) {
            return;
        }
        // What else was sent is not repeated: it can be anything.
        let theirs = Opening::decode(&theirs).map(|it| it.fingerprint.to_string());
        log::error!(
            "{} cannot be used: {mismatch}; its fingerprint is {}, and the one of the shell {}",
            self.opening.name.as_str(),
            theirs.as_deref().unwrap_or("none"),
            self.opening.fingerprint,
        );
    }
}

/// The most bytes of what may come for a number.
#[derive(Clone, Copy)]
pub(crate) struct Most {
    pub(crate) event: u32,
    pub(crate) ended: u32,
}

impl Most {
    pub(crate) const fn of<W: Watch>() -> Self {
        Self {
            event: W::MOST_EVENT,
            ended: W::MOST_ENDED,
        }
    }

    const fn limit(self, header: &FromDaemon) -> Option<u32> {
        match header {
            FromDaemon::Answer { .. } => None,
            FromDaemon::Event { .. } => Some(self.event),
            FromDaemon::Ended { .. } => Some(self.ended),
        }
    }
}

/// Which part of a stream is watched.
pub(crate) struct Part {
    pub(crate) sub: SubId,
    pub(crate) stream: u16,
    pub(crate) body: Arc<Body>,
    pub(crate) most: Most,
}

/// What became of a call.
pub(crate) enum Came {
    Answer(Body),
    /// It was over the limit, and nobody knows what was in it.
    TooLarge,
    Failed(Failed),
}

pub(crate) struct Waiting {
    pub(crate) method: u16,
    /// Of the answer.
    pub(crate) most: u32,
    /// Until it is written.
    pub(crate) parameters: Option<Body>,
    /// From then on.
    number: Option<u64>,
    /// For the work that goes on after the answer.
    pub(crate) then: Option<Then>,
    pub(crate) done: Box<dyn FnOnce(Came) + Send>,
}

/// Who reads what follows an answer.
pub(crate) struct Then {
    pub(crate) sub: SubId,
    pub(crate) reader: Arc<dyn Reader>,
    pub(crate) most: Most,
}

impl Waiting {
    pub(crate) fn new(
        method: u16,
        most: u32,
        parameters: Body,
        then: Option<Then>,
        done: Box<dyn FnOnce(Came) + Send>,
    ) -> Self {
        Self {
            method,
            most,
            parameters: Some(parameters),
            number: None,
            then,
            done,
        }
    }
}

impl Pending for Waiting {
    fn fail(self, failed: Failed) {
        (self.done)(Came::Failed(failed));
        if let Some(then) = self.then {
            then.reader.close();
        }
    }

    fn let_go(self) {
        if let Some(then) = self.then {
            then.reader.close();
        }
    }
}

/// What an event is good for.
pub(crate) enum Took {
    Well,
    /// There is no room for it, and nothing was done.
    NoRoom,
    Not(Trouble),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Trouble {
    TooLarge,
    Unreadable(CannotRead),
}

/// How a stream has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    ForNow,
    ForGood,
}

/// The reader of a stream, whatever type its states have.
pub(crate) trait Reader: Listener {
    /// The first event of a watch is the whole state.
    fn event(&self, body: &Body, first: bool) -> Took;
    /// For an event that had no room.
    fn overrun(&self);
    fn refused(&self, trouble: Trouble);
    fn ended(&self, body: &Body) -> End;
}

/// The updates of one stream, as its subscription and its reader share them.
pub(crate) type Updates<W> = Arc<Post<Inbox<<W as Watch>::State, AskError<<W as Watch>::Refused>>>>;

/// Reads the states of one stream into an inbox.
pub(crate) struct Typed<W: Watch>(pub(crate) Updates<W>);

impl<W: Watch> Listener for Typed<W> {
    fn away(&self, why: Why) {
        self.0.put(|it| it.away(why));
    }

    fn close(&self) {
        self.0.close();
    }
}

impl<W: Watch> Reader for Typed<W> {
    fn event(&self, body: &Body, first: bool) -> Took {
        let bytes = body.bytes().len();
        match W::read_event(body) {
            Ok(Event::State(state)) if first => self.0.put(|it| it.whole(state, bytes)),
            Ok(Event::State(state)) if self.0.look(|it| it.has_room(bytes)) => {
                self.0.put(|it| it.event(state, bytes));
            }
            Ok(Event::State(_)) => return Took::NoRoom,
            Ok(Event::Missed(count)) if !first => self.0.put(|it| it.missed(count)),
            Ok(Event::Missed(_)) => return Took::Not(Trouble::Unreadable(CannotRead::Content)),
            Err(error) => return Took::Not(Trouble::Unreadable(error)),
        }
        Took::Well
    }

    fn overrun(&self) {
        self.0.put(Inbox::overrun);
    }

    fn refused(&self, trouble: Trouble) {
        let error = match trouble {
            Trouble::TooLarge => AskError::Refused(Refused::Unknown(Unknown::TooLarge)),
            Trouble::Unreadable(error) => AskError::Unreadable(error),
        };
        self.0.put(|it| it.refused(error));
    }

    fn ended(&self, body: &Body) -> End {
        match W::read_ended(body) {
            Ok(Ended::Finished) => return End::ForGood,
            Ok(Ended::Stopped | Ended::Closing)
            | Ok(Ended::Refused(Refused::NotDone(NotDone::Stopping))) => {}
            Ok(Ended::Refused(refused)) => {
                self.0.put(|it| it.refused(AskError::Refused(refused)));
            }
            Err(error) => self.refused(Trouble::Unreadable(error)),
        }
        End::ForNow
    }
}

/// What a number stands for. It is there until the last frame of it has come.
#[derive(Clone, Copy)]
enum Open {
    Call {
        id: CallId,
        most: u32,
    },
    /// A call that was stopped.
    LetGo(CallId),
    Watch {
        sub: SubId,
        /// Until the first event.
        control: Option<ControlId>,
        most: Most,
    },
    /// What follows an answer. The machine does not know of it.
    Following {
        sub: SubId,
        first: bool,
        most: Most,
    },
    /// A watch that was stopped, or will be at once.
    Ending(Option<ControlId>),
}

/// The numbers of one connection.
#[derive(Default)]
pub(crate) struct Numbers {
    last: u64,
    open: HashMap<u64, Open>,
    /// To be stopped. The machine does not know of them.
    stops: Vec<u64>,
}

impl Numbers {
    fn give(&mut self, open: Open) -> u64 {
        self.last += 1;
        self.open.insert(self.last, open);
        self.last
    }

    fn stop(&mut self, number: u64, open: Open) {
        self.open.insert(number, open);
        self.stops.push(number);
    }

    fn limit(&self, header: &FromDaemon) -> Option<u32> {
        match (self.open.get(&header.number())?, header) {
            (Open::Call { most, .. }, FromDaemon::Answer { .. }) => Some(*most),
            (Open::Watch { most, .. } | Open::Following { most, .. }, _) => most.limit(header),
            _ => None,
        }
    }
}

/// The body behind a header.
enum Content {
    Body(Body),
    TooLarge,
    /// Nobody wanted it.
    Skipped,
}

impl Wire for Framed {
    type Wanted = Arc<Part>;
    type Name = u64;
    type Pending = Waiting;
    type Reader = dyn Reader;
    type Open = Numbers;
    type Reading = FrameReader<FromDaemon>;
    type Sending = Outgoing;

    fn name(&self) -> &str {
        self.opening.name.as_str()
    }

    async fn open(&self, limits: &Limits, mut stream: &Async<UnixStream>) -> Result<(), Why> {
        let exchange = async {
            let sent = stream.write_all(&self.opening.encode()).await;
            let mut theirs = [0; OPENING_BYTES];
            let read = stream.read_exact(&mut theirs).await;
            read.map_err(|error| broken(&error))?;
            // First this: a daemon that closes for a mismatch has sent its own block.
            if let Err(mismatch) = self.opening.check(&theirs) {
                self.tell(mismatch, theirs);
                return Err(Why::Mismatch(mismatch));
            }
            sent.map_err(|error| broken(&error))
        };
        let silence = async {
            Timer::after(Duration::from_millis(limits.opening)).await;
            Err(Why::Silent)
        };
        or(exchange, silence).await
    }

    fn reading(_: &Limits) -> Self::Reading {
        FrameReader::new()
    }

    fn read(
        shared: &Shared<Self>,
        frames: &mut Self::Reading,
        mut bytes: &[u8],
    ) -> Result<(), Why> {
        while let Some(arrived) = frames
            .feed(&mut bytes, |header| shared.lock().open.limit(header))
            .map_err(|error| Why::Broken(error.to_string()))?
        {
            match arrived {
                Arrived::Frame { header, body } => shared.take(header, Content::Body(body)),
                Arrived::TooLarge { header, .. } => shared.take(header, Content::TooLarge),
                Arrived::Unexpected { header } => shared.take(header, Content::Skipped),
            }?;
        }
        Ok(())
    }

    fn next(state: &mut State<Self>, now: u64) -> Option<Outgoing> {
        loop {
            while let Some(number) = state.open.stops.pop() {
                if state.open.open.contains_key(&number) {
                    return Some(Outgoing::stop(number));
                }
            }
            match state.machine.next_request(now)? {
                Request::Call(id) => {
                    let Some(pending) = state.calls.get_mut(&id) else {
                        continue;
                    };
                    let most = pending.most;
                    let number = state.open.give(Open::Call { id, most });
                    pending.number = Some(number);
                    let parameters = pending.parameters.take().unwrap_or_default();
                    return Some(Outgoing::call(number, pending.method, parameters));
                }
                Request::Subscribe(control, part) => {
                    let number = state.open.give(Open::Watch {
                        sub: part.sub,
                        control: Some(control),
                        most: part.most,
                    });
                    return Some(Outgoing::watch(number, part.stream, part.body.clone()));
                }
                Request::Cancel(control, number) => match state.open.open.get_mut(&number) {
                    Some(open) if !matches!(open, Open::Ending(Some(_))) => {
                        *open = Open::Ending(Some(control));
                        return Some(Outgoing::stop(number));
                    }
                    // It has ended by itself meanwhile, or was stopped already.
                    _ => {
                        state.machine.refused(now, control);
                    }
                },
            }
        }
    }

    async fn send(mut stream: &Async<UnixStream>, mut frame: Outgoing) -> io::Result<()> {
        while !frame.is_done() {
            let parts = frame.parts().map(IoSlice::new);
            match stream.write_vectored(&parts).await? {
                0 => return Err(io::ErrorKind::BrokenPipe.into()),
                count => frame.advance(count),
            }
        }
        Ok(())
    }

    fn nobody_waits(numbers: &mut Numbers, pending: &Waiting) {
        if let Some(number) = pending.number
            && let Some(&Open::Call { id, .. }) = numbers.open.get(&number)
        {
            numbers.stop(number, Open::LetGo(id));
        }
    }

    fn nobody_reads(state: &mut State<Self>, id: SubId) {
        let mut open = state.open.open.iter();
        let following = open.find_map(|(number, open)| match open {
            Open::Following { sub, .. } if *sub == id => Some(*number),
            _ => None,
        });
        if let Some(number) = following {
            state.open.stop(number, Open::Ending(None));
        }
        for pending in state.calls.values_mut() {
            pending.then = pending.then.take().filter(|then| then.sub != id);
        }
    }

    fn lost(state: &mut State<Self>) -> Vec<Arc<dyn Reader>> {
        let open = std::mem::take(&mut state.open).open;
        let over = open.into_values().filter_map(|open| match open {
            Open::Following { sub, .. } => state.readers.remove(&sub),
            _ => None,
        });
        over.collect()
    }
}

impl Shared<Framed> {
    /// A frame from the daemon. An error ends the connection.
    fn take(&self, header: FromDaemon, content: Content) -> Result<(), Why> {
        let number = header.number();
        let now = self.now();
        let mut state = self.lock();
        let State { machine, open, .. } = &mut *state;
        let Some(what) = open.open.get(&number).copied() else {
            return match header {
                _ if number == 0 || number > open.last => Err(Why::Broken(
                    "it answers a number that was never used".to_owned(),
                )),
                FromDaemon::Event { .. } => {
                    open.stop(number, Open::Ending(None));
                    Ok(())
                }
                // Of one that was stopped after its answer.
                _ => Ok(()),
            };
        };
        match (what, header) {
            (Open::Ending(_) | Open::LetGo(_), FromDaemon::Event { .. }) => {}
            (Open::LetGo(id), _) => {
                open.open.remove(&number);
                machine.answered(id);
            }
            (Open::Ending(control), FromDaemon::Ended { .. }) => {
                open.open.remove(&number);
                if let Some(control) = control {
                    machine.refused(now, control);
                }
            }
            (Open::Call { id, .. }, FromDaemon::Answer { .. }) => {
                drop(state);
                self.answered(number, id, content);
            }
            (Open::Watch { sub, control, .. }, FromDaemon::Event { .. }) => {
                drop(state);
                self.event(number, sub, control, &content);
            }
            (Open::Watch { sub, control, .. }, FromDaemon::Ended { .. }) => {
                drop(state);
                self.ended(number, sub, control, &content);
            }
            (Open::Following { sub, first, .. }, FromDaemon::Event { .. }) => {
                drop(state);
                self.followed(number, sub, first, &content);
            }
            (Open::Following { sub, .. }, FromDaemon::Ended { .. }) => {
                open.open.remove(&number);
                let reader = state.readers.remove(&sub);
                drop(state);
                if let Some(reader) = reader {
                    told(&*reader, &content);
                    reader.close();
                }
            }
            _ => {
                return Err(Why::Broken(
                    "it sends another kind of frame than was asked for".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn answered(&self, number: u64, id: CallId, content: Content) {
        let mut state = self.lock();
        state.open.open.remove(&number);
        let waits = state.machine.answered(id);
        let pending = state.calls.remove(&id).filter(|_| waits);
        let Some(mut pending) = pending else {
            return;
        };
        let goes_on = matches!(&content, Content::Body(body) if body.is_result());
        let mut nothing_follows = None;
        if let Some(Then { sub, reader, most }) = pending.then.take() {
            if goes_on {
                let first = true;
                state
                    .open
                    .open
                    .insert(number, Open::Following { sub, first, most });
                state.readers.insert(sub, reader);
            } else {
                nothing_follows = Some(reader);
            }
        }
        drop(state);
        // Reads the result into its type, here and not on the thread that draws.
        (pending.done)(match content {
            Content::Body(body) => Came::Answer(body),
            Content::TooLarge | Content::Skipped => Came::TooLarge,
        });
        if let Some(reader) = nothing_follows {
            reader.close();
        }
    }

    fn event(&self, number: u64, sub: SubId, control: Option<ControlId>, content: &Content) {
        let reader = self.lock().readers.get(&sub).cloned();
        // Without a reader it is accepted, and then cancelled.
        let took = reader.as_ref().map_or(Took::Well, |reader| {
            read(&**reader, content, control.is_some())
        });
        let now = self.now();
        let mut state = self.lock();
        let State { machine, open, .. } = &mut *state;
        match &took {
            Took::Well => {
                if let Some(id) = control {
                    machine.accepted(id, number);
                    if let Some(Open::Watch { control, .. }) = open.open.get_mut(&number) {
                        *control = None;
                    }
                }
            }
            Took::NoRoom | Took::Not(_) => {
                open.open.insert(number, Open::Ending(None));
                if let Took::NoRoom = took {
                    machine.hold(sub, control, number);
                } else {
                    machine.cut(now, sub, control, number);
                }
            }
        }
        drop(state);
        // After the lock has gone, and after the machine knows: the reader may be quick.
        if let Some(reader) = reader {
            self.tell(&*reader, &took);
        }
    }

    fn ended(&self, number: u64, sub: SubId, control: Option<ControlId>, content: &Content) {
        let reader = self.lock().readers.get(&sub).cloned();
        let end = reader.map_or(End::ForNow, |reader| {
            let end = told(&*reader, content);
            if end == End::ForGood {
                reader.close();
            }
            end
        });
        let now = self.now();
        let mut state = self.lock();
        state.open.open.remove(&number);
        let over = match end {
            End::ForNow => {
                state.machine.ended(now, sub, control);
                None
            }
            End::ForGood => {
                state.machine.finished(sub, control);
                state.readers.remove(&sub)
            }
        };
        drop(state);
        drop(over);
    }

    /// An event that follows an answer. It cannot be asked for again, so it ends where a
    /// watch would begin anew.
    fn followed(&self, number: u64, sub: SubId, first: bool, content: &Content) {
        let Some(reader) = self.lock().readers.get(&sub).cloned() else {
            return;
        };
        let took = read(&*reader, content, first);
        let mut state = self.lock();
        if let Took::Well = took {
            if let Some(Open::Following { first, .. }) = state.open.open.get_mut(&number) {
                *first = false;
            }
            return;
        }
        state.open.stop(number, Open::Ending(None));
        state.readers.remove(&sub);
        drop(state);
        self.tell(&*reader, &took);
        reader.close();
    }

    fn tell(&self, reader: &dyn Reader, took: &Took) {
        match took {
            Took::Well => {}
            Took::NoRoom => reader.overrun(),
            Took::Not(trouble) => {
                log::warn!("an event of {} is of no use: {trouble:?}", self.wire.name());
                reader.refused(*trouble);
            }
        }
    }
}

fn read(reader: &dyn Reader, content: &Content, first: bool) -> Took {
    match content {
        Content::Body(body) => reader.event(body, first),
        Content::TooLarge | Content::Skipped => Took::Not(Trouble::TooLarge),
    }
}

fn told(reader: &dyn Reader, content: &Content) -> End {
    match content {
        Content::Body(body) => reader.ended(body),
        Content::TooLarge | Content::Skipped => {
            reader.refused(Trouble::TooLarge);
            End::ForNow
        }
    }
}
