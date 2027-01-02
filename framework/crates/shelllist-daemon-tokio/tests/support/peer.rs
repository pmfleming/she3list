//! A caller for the tests of a daemon: it calls and watches at the same time, on one
//! connection, and it can stop reading and read on later.
//!
//! The daemons' own tests include this file by path. A command line uses `BlockingCaller`,
//! and the shell has a client of its own.
use std::{
    collections::HashMap,
    fmt::Debug,
    marker::PhantomData,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use shelllist_daemon_core::{
    api::{Call, CallThen, CallTo, Daemon, Watch, WatchOf},
    socket::{
        Answer, Arrived, Body, Ended, Event, FrameReader, FromDaemon, Header as _, OPENING_BYTES,
        Opening, Outgoing,
    },
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{
        UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{mpsc, watch},
    task::JoinHandle,
    time::timeout,
};

/// Only reached when something is wrong; a loaded machine must not get there.
pub const PATIENCE: Duration = Duration::from_secs(60);

type Frames = mpsc::UnboundedReceiver<(FromDaemon, Body)>;
type Routes = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<(FromDaemon, Body)>>>>;

/// How much of what has come is read.
#[derive(Clone, Copy, Default)]
struct Reading {
    hangs: bool,
    /// Pieces that are read all the same.
    sips: u64,
}

pub struct Peer<D> {
    daemon: PhantomData<D>,
    writer: OwnedWriteHalf,
    routes: Routes,
    reading: JoinHandle<()>,
    gate: watch::Sender<Reading>,
    last: u64,
}

impl<D> Drop for Peer<D> {
    fn drop(&mut self) {
        // The connection ends with both halves.
        self.reading.abort();
    }
}

/// Connects and says `opening`, and gives the answer of the other side.
pub async fn exchange(
    socket: &Path,
    opening: &Opening,
) -> Result<(UnixStream, [u8; OPENING_BYTES])> {
    let mut stream = UnixStream::connect(socket).await?;
    stream.write_all(&opening.encode()).await?;
    let mut theirs = [0; OPENING_BYTES];
    timeout(PATIENCE, stream.read_exact(&mut theirs)).await??;
    Ok((stream, theirs))
}

impl<D: Daemon> Peer<D> {
    pub async fn open(_daemon: D, socket: &Path) -> Result<Self> {
        let (stream, theirs) = exchange(socket, &D::OPENING).await?;
        D::OPENING
            .check(&theirs)
            .map_err(|error| anyhow!("{error}"))?;
        let (reader, writer) = stream.into_split();
        let routes = Routes::default();
        let (gate, open) = watch::channel(Reading::default());
        let reading = tokio::spawn(read(reader, Arc::clone(&routes), open));
        Ok(Self {
            daemon: PhantomData,
            writer,
            routes,
            reading,
            gate,
            last: 0,
        })
    }

    /// Reads nothing any more, and keeps the connection.
    pub fn hang(&self) {
        self.gate.send_modify(|gate| gate.hangs = true);
    }

    /// Reads about as much as a socket holds, and hangs on. Who reads nothing at all is let go,
    /// and the other side writes again only when most of it is read.
    #[allow(dead_code, reason = "most daemons never read on")]
    pub fn sip(&self) {
        self.gate.send_modify(|gate| gate.sips += 4);
    }

    /// Reads again after [`Peer::hang`].
    #[allow(dead_code, reason = "most daemons never read on")]
    pub fn read_on(&self) {
        self.gate.send_modify(|gate| gate.hangs = false);
    }

    fn number(&mut self) -> (u64, Frames) {
        self.last += 1;
        let (sender, frames) = mpsc::unbounded_channel();
        self.routes.lock().unwrap().insert(self.last, sender);
        (self.last, frames)
    }

    async fn send(&mut self, frame: Outgoing) -> Result<()> {
        for part in frame.parts() {
            timeout(PATIENCE, self.writer.write_all(part)).await??;
        }
        Ok(())
    }

    /// Sends a call and does not wait. [`Peer::answer`] does.
    pub async fn ask<C: CallTo<D>>(&mut self, params: &C::Params) -> Result<Asked<C>> {
        let body = C::write_params(params)?;
        let (number, frames) = self.number();
        self.send(Outgoing::call(number, C::NUMBER, body)).await?;
        let call = PhantomData;
        Ok(Asked {
            number,
            frames,
            call,
        })
    }

    pub async fn call<C: CallTo<D>>(
        &mut self,
        params: &C::Params,
    ) -> Result<Answer<C::Result, C::Refused>> {
        self.ask::<C>(params).await?.answer().await
    }

    /// A call of anything with any body, for what no typed caller can send.
    pub async fn call_raw(&mut self, method: u16, body: Body) -> Result<Body> {
        let (number, mut frames) = self.number();
        self.send(Outgoing::call(number, method, body)).await?;
        Ok(next(&mut frames).await?.1)
    }

    /// The same for a watch.
    pub async fn watch_raw(&mut self, stream: u16, part: Body) -> Result<Body> {
        let (number, mut frames) = self.number();
        self.send(Outgoing::watch(number, stream, part)).await?;
        Ok(next(&mut frames).await?.1)
    }

    pub async fn watch<W: WatchOf<D>>(&mut self, part: &W::Part) -> Result<Watching<W>> {
        let body = W::write_part(part)?;
        let (number, frames) = self.number();
        self.send(Outgoing::watch(number, W::NUMBER, body)).await?;
        let stream = PhantomData;
        Ok(Watching {
            number,
            frames,
            stream,
        })
    }

    /// Says that it is enough, and waits until the daemon has heard it.
    pub async fn stop<W>(&mut self, mut watching: Watching<W>) -> Result<()>
    where
        W: Watch<Refused: Debug>,
    {
        self.send(Outgoing::stop(watching.number)).await?;
        let ended = watching.end().await?;
        ensure!(matches!(ended, Ended::Stopped), "{ended:?}");
        Ok(())
    }
}

/// A call that was sent.
pub struct Asked<C> {
    number: u64,
    frames: Frames,
    call: PhantomData<C>,
}

impl<C: Call> Asked<C> {
    pub async fn answer(&mut self) -> Result<Answer<C::Result, C::Refused>> {
        match next(&mut self.frames).await? {
            (FromDaemon::Answer { .. }, body) => {
                ensure!(body.length() <= C::MOST_ANSWER, "more than was promised");
                Ok(C::read_answer(&body)?)
            }
            (other, _) => bail!("no answer but {other:?}"),
        }
    }

    /// After a result: how the work goes on.
    pub fn then(self) -> Watching<C::Then>
    where
        C: CallThen,
    {
        Watching {
            number: self.number,
            frames: self.frames,
            stream: PhantomData,
        }
    }
}

/// What comes for one watch.
pub struct Watching<W> {
    number: u64,
    frames: Frames,
    stream: PhantomData<W>,
}

impl<W: Watch<Refused: Debug>> Watching<W> {
    /// The next event, or how it ended.
    pub async fn next(&mut self) -> Result<Result<Event<W::State>, Ended<W::Refused>>> {
        match next(&mut self.frames).await? {
            (FromDaemon::Event { .. }, body) => Ok(Ok(W::read_event(&body)?)),
            (FromDaemon::Ended { .. }, body) => Ok(Err(W::read_ended(&body)?)),
            (other, _) => bail!("no event but {other:?}"),
        }
    }

    /// The next state. What was missed is passed over.
    pub async fn state(&mut self) -> Result<W::State> {
        loop {
            match self.next().await? {
                Ok(Event::State(state)) => return Ok(state),
                Ok(Event::Missed(_)) => {}
                Err(ended) => bail!("{} ended: {ended:?}", W::NAME),
            }
        }
    }

    /// The first state that fits.
    pub async fn until(&mut self, fits: impl Fn(&W::State) -> bool) -> Result<W::State> {
        let wait = async {
            loop {
                let state = self.state().await?;
                if fits(&state) {
                    return Ok(state);
                }
            }
        };
        timeout(PATIENCE, wait)
            .await
            .with_context(|| format!("nothing of {} fits", W::NAME))?
    }

    /// How it ends. The events before that are passed over.
    pub async fn end(&mut self) -> Result<Ended<W::Refused>> {
        loop {
            if let Err(ended) = self.next().await? {
                return Ok(ended);
            }
        }
    }
}

async fn next(frames: &mut Frames) -> Result<(FromDaemon, Body)> {
    let frame = timeout(PATIENCE, frames.recv()).await;
    frame
        .context("nothing comes")?
        .context("the connection ended")
}

async fn read(mut stream: OwnedReadHalf, routes: Routes, mut gate: watch::Receiver<Reading>) {
    let mut reader = FrameReader::<FromDaemon>::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut sips = 0;
    loop {
        let opened = gate.wait_for(|gate| !gate.hangs || gate.sips > sips).await;
        let Ok(Reading { hangs, .. }) = opened.map(|gate| *gate) else {
            break;
        };
        sips += u64::from(hangs);
        let count = tokio::select! {
            biased;
            _ = gate.wait_for(|gate| gate.hangs), if !hangs => continue,
            count = stream.read(&mut buffer) => count,
        };
        let Ok(count @ 1..) = count else {
            break;
        };
        let mut bytes = &buffer[..count];
        while let Ok(Some(arrived)) = reader.feed(&mut bytes, |_| Some(1 << 27)) {
            if let Arrived::Frame { header, body } = arrived
                && let Some(route) = routes.lock().unwrap().get(&header.number())
            {
                let _ = route.send((header, body));
            }
        }
    }
    // Whoever waits hears that nothing comes any more.
    routes.lock().unwrap().clear();
}
