//! One connection, from its opening to its end.
use std::{
    future::Future,
    io::{self, ErrorKind},
    panic::AssertUnwindSafe,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use futures::{FutureExt as _, StreamExt as _, stream::BoxStream};
use shelllist_daemon_core::{
    ExecutionMode, ReadBuffer, api,
    socket::{
        Arrived, BadFrame, Body, Ended, Fingerprint, FrameReader, FromCaller, Mismatch, NotDone,
        OPENING_BYTES, Opening, Outgoing, Refused, Unknown,
    },
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{
        UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{Notify, watch},
    task::JoinSet,
    time::{sleep, timeout},
};

use super::{
    Asker, Caller, Change, Daemon, FrameService, ServedMethod, Watched, new_ticket,
    outbox::{Misused, Outbox, Over},
    places::Place,
};
use crate::{
    AbortOnDrop,
    abandoned::{DetachOnDrop, WorkOutcome, WorkTicket, bounded_cleanup},
};

/// In place of the text of a panic, which can have a parameter in it.
const PANICKED: &str = "its own message is not repeated here";

/// Why a connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The caller closed it.
    Left,
    /// The daemon is going away.
    Stopped,
    TooSlow,
    /// It takes each frame in time, and never comes to the last one.
    Behind,
    BadFrame(BadFrame),
    Misused(Misused),
    Broken(ErrorKind),
}

impl From<Misused> for End {
    fn from(misused: Misused) -> Self {
        Self::Misused(misused)
    }
}

impl From<io::Error> for End {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => Self::Left,
            kind => Self::Broken(kind),
        }
    }
}

impl End {
    fn log(self, caller: &Caller) {
        let caller = caller.id();
        let reason = match self {
            Self::Left => return tracing::debug!(caller, "a caller has left"),
            Self::Stopped => return tracing::debug!(caller, "a connection was closed: stopping"),
            Self::TooSlow => "it did not take a frame in time".to_owned(),
            Self::Behind => "it has not caught up in time".to_owned(),
            Self::BadFrame(error) => error.to_string(),
            Self::Misused(Misused::Number) => "a number that is not above all earlier ones".into(),
            Self::Misused(Misused::Stop) => "a stop for a number that was never used".into(),
            Self::Broken(kind) => kind.to_string(),
        };
        tracing::warn!(caller, reason, "a connection was closed");
    }
}

/// Why a connection was over before it began.
enum Unopened {
    Left,
    /// With the fingerprint of the other side, if it has one.
    Mismatch(Mismatch, Option<Fingerprint>),
    Broken(ErrorKind),
}

impl From<io::Error> for Unopened {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => {
                Self::Left
            }
            kind => Self::Broken(kind),
        }
    }
}

async fn open(stream: &mut UnixStream, ours: &Opening) -> Result<(), Unopened> {
    stream.write_all(&ours.encode()).await?;
    let mut theirs = [0; OPENING_BYTES];
    stream.read_exact(&mut theirs).await?;
    ours.check(&theirs).map_err(|mismatch| {
        let theirs = Opening::decode(&theirs).ok();
        Unopened::Mismatch(mismatch, theirs.map(|it| it.fingerprint))
    })
}

struct Connection<S: FrameService> {
    daemon: Arc<Daemon<S>>,
    caller: Caller,
    outbox: Outbox,
}

/// Tells the service that the caller has gone, also if the connection's task is dropped.
struct Leave<S: FrameService>(Option<Arc<Connection<S>>>);

impl<S: FrameService> Drop for Leave<S> {
    fn drop(&mut self) {
        if let Some(connection) = self.0.take() {
            connection.caller.gone.store(true, Ordering::SeqCst);
            tokio::spawn(connection.clean_up());
        }
    }
}

pub(super) async fn serve<S: FrameService>(
    daemon: Arc<Daemon<S>>,
    mut stream: UnixStream,
    mut stopping: watch::Receiver<bool>,
) {
    let opened = tokio::select! {
        opened = timeout(daemon.limits.opening, open(&mut stream, &S::OPENING)) => opened,
        _ = stopping.wait_for(|it| *it) => return,
    };
    match opened {
        Ok(Ok(())) => {}
        // Whoever looks whether the daemon is there does just this.
        Ok(Err(Unopened::Left)) => return tracing::debug!("a caller has left before its opening"),
        Ok(Err(Unopened::Mismatch(reason, theirs))) => {
            return tracing::warn!(
                %reason,
                ours = %S::OPENING.fingerprint,
                theirs = theirs.map_or_else(|| "none".to_owned(), |it| it.to_string()),
                "a caller was turned away by its opening"
            );
        }
        Ok(Err(Unopened::Broken(reason))) => {
            return tracing::warn!(%reason, "a caller was lost in its opening");
        }
        Err(_) => {
            return tracing::warn!(
                "a caller was turned away: it sent no whole opening in time; it may speak lines of JSON"
            );
        }
    }
    let caller = match Caller::new() {
        Ok(caller) => caller,
        Err(error) => return tracing::error!(%error, "a caller was turned away"),
    };
    let connection = Arc::new(Connection {
        outbox: Outbox::new(&daemon.limits, &daemon.shares),
        daemon,
        caller,
    });
    let mut leave = Leave(Some(connection.clone()));
    let mut tasks = JoinSet::new();
    let (reader, writer) = stream.into_split();
    let end = tokio::select! {
        end = connection.read(reader, &mut tasks) => end,
        end = connection.write(writer) => end,
        end = connection.stop(stopping) => end,
    };
    end.log(&connection.caller);
    connection.caller.gone.store(true, Ordering::SeqCst);
    // Those who wait for answers, not the work itself: it may go on.
    tasks.shutdown().await;
    leave.0 = None;
    connection.clean_up().await;
}

/// One call on its way through the service.
struct Asked {
    number: u64,
    method: u16,
    served: ServedMethod,
    parameters: Body,
    place: Arc<Place>,
}

impl<S: FrameService> Connection<S> {
    async fn stop(&self, mut stopping: watch::Receiver<bool>) -> End {
        let _ = stopping.wait_for(|it| *it).await;
        self.outbox.close();
        // The writer ends the connection when the last answer is written.
        sleep(self.daemon.limits.closing).await;
        End::Stopped
    }

    async fn write(&self, mut stream: OwnedWriteHalf) -> End {
        let limits = &self.daemon.limits;
        // How much longer the caller has let us wait than there was nothing for it. That nothing
        // waits for a moment says little: for a slow reader it is often because of what was
        // left out.
        let mut behind = Duration::ZERO;
        loop {
            let idle = Instant::now();
            let Some(mut leaving) = self.outbox.next().await else {
                return End::Stopped;
            };
            behind = behind.saturating_sub(idle.elapsed());
            let begun = Instant::now();
            let writing = write_frame(&mut stream, &mut leaving.frame);
            let left = limits.behind.saturating_sub(behind);
            match timeout(limits.write.min(left), writing).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return error.into(),
                Err(_) if left < limits.write => return End::Behind,
                Err(_) => return End::TooSlow,
            }
            behind += begun.elapsed();
        }
    }

    async fn read(self: &Arc<Self>, mut stream: OwnedReadHalf, tasks: &mut JoinSet<()>) -> End {
        let mut buffer = ReadBuffer::default();
        let mut frames = FrameReader::new();
        loop {
            self.outbox.room().await;
            let count = match stream.read(buffer.space()).await {
                Ok(0) => return frames.finish().map_or_else(End::BadFrame, |()| End::Left),
                Ok(count) => count,
                Err(error) => return error.into(),
            };
            let read = buffer.take(count, |mut bytes| {
                while let Some(arrived) = frames
                    .feed(&mut bytes, |header| self.limit(header))
                    .map_err(End::BadFrame)?
                {
                    self.take(arrived, tasks)?;
                }
                Ok(())
            });
            if let Err(end) = read {
                return end;
            }
            while tasks.try_join_next().is_some() {}
        }
    }

    fn limit(&self, header: &FromCaller) -> Option<u32> {
        let service = &self.daemon.service;
        match *header {
            FromCaller::Call { method, .. } => service
                .method(method)
                .map(|it| u32::try_from(it.policy.request_bytes).unwrap_or(u32::MAX)),
            FromCaller::Watch { stream, .. } => service.stream(stream).map(|it| it.part),
            FromCaller::Stop { .. } => Some(0),
        }
    }

    fn take(
        self: &Arc<Self>,
        arrived: Arrived<FromCaller>,
        tasks: &mut JoinSet<()>,
    ) -> Result<(), End> {
        let (header, body) = match arrived {
            Arrived::Frame { header, body } => (header, Ok(body)),
            Arrived::TooLarge { header, most, .. } => (header, Err(NotDone::TooLarge { most })),
            Arrived::Unexpected { header } => (header, Err(NotDone::NotServed)),
        };
        match header {
            FromCaller::Stop { number } => self.outbox.stop(number)?,
            FromCaller::Call { number, method } => {
                self.outbox.begin(number)?;
                match self.admit_call(number, method, body) {
                    Ok(asked) => {
                        let over = self.outbox.open_call(number);
                        tasks.spawn(self.clone().call(asked, over));
                    }
                    Err(why) => {
                        self.turned_away(number, why);
                        self.outbox.turn_away_call(number, why);
                    }
                }
            }
            FromCaller::Watch { number, stream } => {
                self.outbox.begin(number)?;
                match self.admit_watch(number, body) {
                    Ok((part, (over, caught_up))) => {
                        let watch = self.clone().watch(number, stream, part, over, caught_up);
                        tasks.spawn(watch);
                    }
                    Err(why) => {
                        self.turned_away(number, why);
                        self.outbox.turn_away_watch(number, why);
                    }
                }
            }
        }
        Ok(())
    }

    fn turned_away(&self, number: u64, reason: NotDone) {
        let caller = self.caller.id();
        tracing::debug!(caller, number, ?reason, "a request was turned away");
    }

    fn admit_call(
        &self,
        number: u64,
        method: u16,
        body: Result<Body, NotDone>,
    ) -> Result<Asked, NotDone> {
        if self.outbox.is_closing() {
            return Err(NotDone::Stopping);
        }
        let parameters = body?;
        let daemon = &self.daemon;
        let served = daemon.service.method(method).ok_or(NotDone::NotServed)?;
        // Work that never ends must not gather over many connections.
        if daemon.abandoned.saturation().is_some() {
            return Err(NotDone::Busy);
        }
        let place = daemon.places.take(method, &self.caller.id, &served.policy);
        Ok(Asked {
            number,
            method,
            served,
            parameters,
            place: Arc::new(place.ok_or(NotDone::Busy)?),
        })
    }

    fn admit_watch(
        &self,
        number: u64,
        body: Result<Body, NotDone>,
    ) -> Result<(Body, (Over, Arc<Notify>)), NotDone> {
        if self.outbox.is_closing() {
            return Err(NotDone::Stopping);
        }
        let part = body?;
        let open = self.outbox.open_watch(number).ok_or(NotDone::Busy)?;
        Ok((part, open))
    }

    /// Waits for a call. The work is a task of its own, because it may go on without this.
    async fn call(self: Arc<Self>, asked: Asked, mut over: Over) {
        let Asked {
            number,
            method,
            served,
            parameters,
            place,
        } = asked;
        let ticket = WorkTicket::new(
            "socket call",
            served.name,
            number.to_string(),
            self.caller.id.clone(),
            Some(self.daemon.abandoned.clone()),
        );
        let asker = Asker::new(self.caller.clone());
        let working = {
            let (this, ticket, place) = (self.clone(), ticket.clone(), place.clone());
            let asker = asker.clone();
            async move {
                let _place = place;
                this.work(asker, method, served.name, parameters, &ticket)
                    .await
            }
        };
        let mut work = tokio::spawn(working);
        // A read may be dropped with whoever waits for it. Everything else goes on.
        let is_read = served.policy.execution == ExecutionMode::Read;
        let _abort = is_read.then(|| AbortOnDrop(work.abort_handle()));
        let _detach = (!is_read).then(|| DetachOnDrop {
            ticket: ticket.clone(),
            work: work.abort_handle(),
            reason: "connection closed",
        });
        let most = Duration::from_millis(served.policy.ack_budget_ms.into());
        let waited = tokio::select! {
            biased;
            _ = &mut over => {
                if !is_read {
                    ticket.detach("stopped by its caller");
                }
                return;
            }
            waited = timeout(most, &mut work) => waited,
        };
        let answer = match waited {
            Ok(joined) => joined.ok(),
            Err(_) if is_read => {
                let caller = self.caller.id();
                tracing::warn!(
                    caller,
                    number,
                    operation = served.name,
                    "a read took too long and was dropped"
                );
                None
            }
            Err(_) if ticket.detach("reply deadline") => None,
            // It ended just now.
            Err(_) => (&mut work).await.ok(),
        };
        let late = || api::refusal(&Refused::Unknown(Unknown::Late));
        let answer = answer.unwrap_or_else(late);
        let Some(stream) = served.then.filter(|_| answer.is_result()) else {
            return self.outbox.answer(number, answer, Some(place));
        };
        let Some(caught_up) = self.outbox.answer_and_go_on(number, answer, Some(place)) else {
            return;
        };
        match asker.take() {
            None => self.outbox.end(number, api::ended(&Ended::Finished)),
            Some((which, Ok(part))) if which == stream => {
                self.watch(number, stream, part, over, caught_up).await;
            }
            Some(_) => {
                let ticket = new_ticket();
                let operation = served.name;
                tracing::error!(
                    ticket,
                    operation,
                    "what follows a result is not as declared"
                );
                let ended = Ended::Refused(Refused::Failed { ticket });
                self.outbox.end(number, api::ended(&ended));
            }
        }
    }

    async fn work(
        self: Arc<Self>,
        asker: Asker,
        method: u16,
        name: &'static str,
        parameters: Body,
        ticket: &WorkTicket,
    ) -> Body {
        tracing::debug!(caller = self.caller.id(), method = name, "asked");
        let service = &self.daemon.service;
        let call = async { service.call(asker, method, parameters).await };
        let (answer, settled) = match AssertUnwindSafe(call).catch_unwind().await {
            Ok(answer) => (answer, ticket.finish(WorkOutcome::Succeeded)),
            Err(_) => {
                let broke = Unknown::Broke {
                    ticket: self.broke(name),
                };
                let settled = ticket.finish(WorkOutcome::Panicked(PANICKED));
                (api::refusal(&Refused::Unknown(broke)), settled)
            }
        };
        drop(settled);
        if self.caller.is_gone() {
            // It can have claimed something after the caller was cleaned up.
            self.clean_up().await;
        }
        answer
    }

    /// Gives the ticket by which the journal knows it.
    fn broke(&self, operation: &'static str) -> u64 {
        let ticket = new_ticket();
        let caller = self.caller.id();
        tracing::error!(
            ticket,
            caller,
            operation,
            "the service panicked; {PANICKED}"
        );
        ticket
    }

    async fn watch(
        self: Arc<Self>,
        number: u64,
        stream: u16,
        part: Body,
        mut over: Over,
        caught_up: Arc<Notify>,
    ) {
        let following = AssertUnwindSafe(self.follow(number, stream, &part, &caught_up));
        let ended = tokio::select! {
            biased;
            _ = &mut over => return,
            ended = following.catch_unwind() => ended,
        };
        let ended = ended.unwrap_or_else(|_| {
            let name = self.daemon.service.stream(stream);
            let ticket = self.broke(name.map_or("a stream", |it| it.name));
            api::ended(&Ended::Refused(Refused::Failed { ticket }))
        });
        self.outbox.end(number, ended);
    }

    /// Passes on what the service tells, and gives how it ended.
    async fn follow(&self, number: u64, stream: u16, part: &Body, caught_up: &Notify) -> Body {
        let mut finished = false;
        let most = Some(self.daemon.limits.state);
        let mut changes = match self.whole(number, stream, part, most).await {
            Ok(changes) => changes,
            Err(ended) => return ended,
        };
        loop {
            let behind = self.outbox.is_behind(number);
            if finished && !behind {
                return api::ended(&Ended::Finished);
            }
            tokio::select! {
                biased;
                // Until here the old changes were counted. Now they begin anew.
                () = caught_up.notified(), if behind => {
                    // However long it takes to have room: who does not read is cut off.
                    changes = match self.whole(number, stream, part, None).await {
                        Ok(changes) => changes,
                        Err(ended) => return ended,
                    };
                    finished = false;
                }
                change = changes.next(), if !finished => match change {
                    Some(Change::Event(event)) => self.outbox.event(number, event),
                    Some(Change::Lost(count)) => self.outbox.lost(number, count),
                    Some(Change::Ended(ended)) => return ended,
                    None => finished = true,
                },
            }
        }
    }

    /// Sends the whole state, and gives what comes after it. While too much waits to be
    /// written the state is not kept, but asked for again when there is room, which may take
    /// `most`.
    async fn whole(
        &self,
        number: u64,
        stream: u16,
        part: &Body,
        most: Option<Duration>,
    ) -> Result<BoxStream<'static, Change>, Body> {
        loop {
            let Watched { state, changes } = self.begin(stream, part).await?;
            let size = state.length() as usize;
            if self.outbox.state(number, state) {
                return Ok(changes);
            }
            drop(changes);
            let has_room = self.outbox.has_bytes(size);
            let late = match most {
                Some(most) => timeout(most, has_room).await.is_err(),
                None => {
                    has_room.await;
                    false
                }
            };
            if late {
                self.turned_away(number, NotDone::Busy);
                let busy = Refused::NotDone(NotDone::Busy);
                return Err(api::ended(&Ended::Refused(busy)));
            }
        }
    }

    async fn begin(&self, stream: u16, part: &Body) -> Result<Watched, Body> {
        let watch = self.daemon.service.watch(&self.caller, stream, part);
        match timeout(self.daemon.limits.state, watch).await {
            Ok(watched) => watched,
            Err(_) => {
                tracing::warn!(
                    caller = self.caller.id(),
                    stream,
                    "a watch had no state in time"
                );
                Err(api::ended(&Ended::Refused(Refused::Unknown(Unknown::Late))))
            }
        }
    }

    /// What the caller owned is released, in the time there is for it or after.
    fn clean_up(self: Arc<Self>) -> impl Future<Output = ()> + Send {
        let limits = &self.daemon.limits;
        let (owner, most) = (self.caller.id.clone(), limits.cleanup);
        let abandoned = self.daemon.abandoned.clone();
        bounded_cleanup(owner, most, abandoned, async move {
            self.daemon.service.gone(&self.caller).await;
        })
    }
}

async fn write_frame(stream: &mut OwnedWriteHalf, frame: &mut Outgoing) -> io::Result<()> {
    while !frame.is_done() {
        let parts = frame.parts().map(io::IoSlice::new);
        match stream.write_vectored(&parts).await {
            Ok(0) => return Err(ErrorKind::BrokenPipe.into()),
            Ok(count) => frame.advance(count),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
