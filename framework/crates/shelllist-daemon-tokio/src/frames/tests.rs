//! The listener over a real socket in a temporary folder, against callers that the tests play
//! byte by byte, and against the blocking caller of the framework.
use std::{
    io::Write as _,
    ops::ControlFlow,
    path::PathBuf,
    sync::{Mutex, atomic::AtomicUsize},
};

use serde::{Deserialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    BlockingCaller, CallShape, CannotConnect, NoAnswer, Sensitivity, WatchShape,
    socket::{
        ApiName, Arrived, Ended, Fingerprint, FrameReader, FromDaemon, HEADER_BYTES, Header as _,
        Mismatch, Never, OPENING_BYTES, Outgoing, Secret,
    },
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::{Notify, oneshot},
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};

use super::*;
use crate::{abandoned::capture::Logs, socket::tests::Directory};

const LONG: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_millis(150);
/// The passphrase of every test. It may be seen nowhere.
const PASSPHRASE: &str = "correct horse battery staple";

const fn opening(name: &str, build: u8) -> Opening {
    Opening {
        name: ApiName::new(name),
        fingerprint: Fingerprint::from_bytes([build; 32]),
    }
}

// The api of the tests, written by hand: two methods and a stream.

const OURS: Opening = opening("test-api", 1);
const UNLOCK: u16 = 1;
const WORK: u16 = 2;
const COUNT: u16 = 1;
const MOST: u32 = 256;

#[derive(Debug, Serialize, Deserialize)]
struct Unlock {
    passphrase: Secret<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum NotUnlocked {
    Wrong,
}

/// What the slow method does when it is let on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Work {
    Finish,
    Panic,
    /// More than an answer may have.
    Large,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Part {
    Numbers,
    /// Ends by itself after one event.
    Done,
    /// Refuses with a word of its own.
    Refuse,
    Panic(String),
    /// Never has a state.
    Silent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum NotWatched {
    NoSuchPart,
}

struct Service {
    execution: ExecutionMode,
    time: u32,
    at_once: usize,
    /// How often the slow method was begun and ended.
    begun: AtomicUsize,
    ended: AtomicUsize,
    /// Lets one of them on.
    go: Notify,
    gone: Mutex<Vec<String>>,
    numbers: broadcast::Sender<Arc<Body>>,
    number: AtomicU64,
    watched: AtomicUsize,
}

impl Service {
    fn new() -> Self {
        Self {
            execution: ExecutionMode::Effect,
            time: 30_000,
            at_once: 8,
            begun: AtomicUsize::new(0),
            ended: AtomicUsize::new(0),
            go: Notify::new(),
            gone: Mutex::default(),
            numbers: broadcast::channel(1_000).0,
            number: AtomicU64::new(0),
            watched: AtomicUsize::new(0),
        }
    }

    /// One event, encoded once. Its content is as long as asked for.
    fn count(&self, filling: usize) -> Arc<Body> {
        let number = self.number.fetch_add(1, Ordering::SeqCst) + 1;
        let event = event_body(&(number, vec![0_u8; filling]), u32::MAX).unwrap();
        let _ = self.numbers.send(event.clone());
        event
    }

    async fn begun(&self, count: usize) {
        until(|| self.begun.load(Ordering::SeqCst) == count).await;
    }

    async fn ended(&self, count: usize) {
        until(|| self.ended.load(Ordering::SeqCst) == count).await;
    }

    async fn watchers(&self, count: usize) {
        until(|| self.numbers.receiver_count() == count).await;
    }
}

async fn until(mut is: impl FnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !is() {
        assert!(Instant::now() < end, "it never came to be");
        sleep(Duration::from_millis(2)).await;
    }
}

impl FrameService for Service {
    const OPENING: Opening = OURS;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        let (name, execution) = match method {
            UNLOCK => ("unlock", ExecutionMode::Effect),
            WORK => ("work", self.execution),
            _ => return None,
        };
        let policy = MethodPolicy {
            request_bytes: MOST as usize,
            ack_budget_ms: self.time,
            max_owner_in_flight: self.at_once,
            ..MethodPolicy::new(execution, Sensitivity::Effect, "test")
        };
        Some(ServedMethod { name, policy })
    }

    fn stream(&self, stream: u16) -> Option<ServedStream> {
        let served = ServedStream {
            name: "count",
            part: MOST,
        };
        (stream == COUNT).then_some(served)
    }

    async fn call(&self, _caller: &Caller, method: u16, parameters: Body) -> Body {
        if method == UNLOCK {
            let answer = match parameters.read::<Unlock>() {
                Ok(it) if it.passphrase.reveal_secret() == PASSPHRASE => Ok(()),
                Ok(it) if it.passphrase.reveal_secret().is_empty() => {
                    panic!("what was sent: {PASSPHRASE}")
                }
                Ok(_) => Err(Refused::Said(NotUnlocked::Wrong)),
                Err(_) => Err(Refused::NotDone(NotDone::Unreadable)),
            };
            return answer_body(&answer, MOST);
        }
        struct Ends<'a>(&'a AtomicUsize);
        impl Drop for Ends<'_> {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let _ends = Ends(&self.ended);
        self.begun.fetch_add(1, Ordering::SeqCst);
        self.go.notified().await;
        let size = match parameters.read::<Work>().unwrap() {
            Work::Finish => 3,
            Work::Large => MOST as usize,
            Work::Panic => panic!("in the middle"),
        };
        answer_body::<_, Never>(&Ok(vec![7_u8; size]), MOST)
    }

    async fn watch(&self, _caller: &Caller, _stream: u16, part: &Body) -> Result<Watched, Body> {
        self.watched.fetch_add(1, Ordering::SeqCst);
        // Before the state is read, so that nothing falls between the two.
        let changes = self.numbers.subscribe();
        let now = || {
            event_body(
                &(self.number.load(Ordering::SeqCst), Vec::<u8>::new()),
                MOST,
            )
        };
        let refused = |refused| Body::write(&Ended::Refused(refused), MOST).unwrap();
        match part.read::<Part>() {
            Ok(Part::Numbers) => Ok(Watched::following(now().unwrap(), changes)),
            Ok(Part::Done) => {
                let last = Change::Event(event_body(&(99_u64, vec![0_u8]), MOST).unwrap());
                Ok(Watched::new(now().unwrap(), futures::stream::iter([last])))
            }
            Ok(Part::Refuse) => Err(refused(Refused::Said(NotWatched::NoSuchPart))),
            Ok(Part::Panic(text)) => panic!("{text}"),
            Ok(Part::Silent) => future::pending().await,
            Err(_) => Err(refused(Refused::NotDone(NotDone::Unreadable))),
        }
    }

    async fn gone(&self, caller: &Caller) {
        assert!(caller.is_gone());
        self.gone.lock().unwrap().push(caller.id().to_owned());
    }
}

/// A listener at work.
struct Door {
    folder: Directory,
    path: PathBuf,
    service: Arc<Service>,
    stop: Option<oneshot::Sender<()>>,
    serving: JoinHandle<Result<()>>,
}

impl Door {
    async fn open(service: Service, limits: FrameLimits) -> Self {
        Self::open_for(service, limits, |_| {}).await
    }

    async fn open_for(
        service: Service,
        limits: FrameLimits,
        change: impl FnOnce(&mut FrameListener),
    ) -> Self {
        let folder = Directory::new();
        let mut listener = FrameListener::bind(&folder.0, "test").await.unwrap();
        change(&mut listener);
        let path = listener.path().to_owned();
        let (stop, stopped) = oneshot::channel::<()>();
        let service = Arc::new(service);
        let serving = tokio::spawn(listener.serve(service.clone(), limits, async {
            let _ = stopped.await;
        }));
        Self {
            folder,
            path,
            service,
            stop: Some(stop),
            serving,
        }
    }

    async fn usual() -> Self {
        Self::open(Service::new(), FrameLimits::default()).await
    }

    fn stop(&mut self) {
        drop(self.stop.take());
    }

    async fn closed(mut self) -> Arc<Service> {
        self.stop();
        timeout(LONG, &mut self.serving)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        self.service.clone()
    }

    /// A connection of which nothing was sent yet.
    async fn stream(&self) -> UnixStream {
        UnixStream::connect(&self.path).await.unwrap()
    }

    async fn caller(&self) -> Peer {
        let mut stream = self.stream().await;
        stream.write_all(&OURS.encode()).await.unwrap();
        let mut theirs = [0; OPENING_BYTES];
        stream.read_exact(&mut theirs).await.unwrap();
        OURS.check(&theirs).unwrap();
        Peer {
            stream,
            frames: FrameReader::new(),
            unread: Vec::new(),
        }
    }
}

/// A caller that the test plays.
struct Peer {
    stream: UnixStream,
    frames: FrameReader<FromDaemon>,
    unread: Vec<u8>,
}

fn bytes(frame: &Outgoing) -> Vec<u8> {
    frame.parts().concat()
}

fn body<T: Serialize>(value: &T) -> Body {
    Body::write(value, u32::MAX).unwrap()
}

fn unlock(number: u64, passphrase: &str) -> Outgoing {
    let passphrase = Secret::new(passphrase.to_owned());
    Outgoing::call(number, UNLOCK, body(&Unlock { passphrase }))
}

impl Peer {
    async fn send(&mut self, frame: Outgoing) {
        self.stream.write_all(&bytes(&frame)).await.unwrap();
    }

    async fn work(&mut self, number: u64, work: Work) {
        self.send(Outgoing::call(number, WORK, body(&work))).await;
    }

    async fn watch(&mut self, number: u64, part: &Part) {
        self.send(Outgoing::watch(number, COUNT, body(part))).await;
    }

    /// `None` when the connection is over.
    async fn next(&mut self) -> Option<(FromDaemon, Body)> {
        loop {
            let mut rest = self.unread.as_slice();
            let arrived = self.frames.feed(&mut rest, |_| Some(u32::MAX)).unwrap();
            self.unread = rest.to_vec();
            match arrived {
                Some(Arrived::Frame { header, body }) => return Some((header, body)),
                Some(other) => panic!("{other:?}"),
                None => {}
            }
            let mut part = vec![0; 64 * 1024];
            let read = timeout(LONG, self.stream.read(&mut part)).await;
            match read.expect("nothing came") {
                Ok(count) if count > 0 => self.unread = part[..count].to_vec(),
                Ok(_) => return None,
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return None,
                Err(error) => panic!("{error}"),
            }
        }
    }

    async fn answer<R: DeserializeOwned, E: DeserializeOwned>(
        &mut self,
        number: u64,
    ) -> Answer<R, E> {
        let (header, body) = self.next().await.expect("the connection is over");
        assert_eq!(header, FromDaemon::Answer { number });
        body.read().unwrap()
    }

    /// What the listener itself says, whatever was called.
    async fn refused(&mut self, number: u64) -> Refused<Never> {
        self.answer::<(), Never>(number).await.unwrap_err()
    }

    async fn event(&mut self, number: u64) -> Event<(u64, Vec<u8>)> {
        let (header, body) = self.next().await.expect("the connection is over");
        assert_eq!(header, FromDaemon::Event { number });
        body.read().unwrap()
    }

    /// The number in the event.
    async fn count(&mut self, number: u64) -> u64 {
        match self.event(number).await {
            Event::State((count, _)) => count,
            Event::Missed(count) => panic!("missed {count}"),
        }
    }

    async fn ended(&mut self, number: u64) -> Ended<NotWatched> {
        let (header, body) = self.next().await.expect("the connection is over");
        assert_eq!(header, FromDaemon::Ended { number });
        body.read().unwrap()
    }

    /// The connection is as good as new.
    async fn is_heard(&mut self, number: u64) {
        self.send(unlock(number, PASSPHRASE)).await;
        assert_eq!(self.answer::<(), NotUnlocked>(number).await, Ok(()));
    }

    async fn is_closed(&mut self) {
        assert!(self.next().await.is_none(), "it goes on");
    }
}

/// All that comes until the other side closes.
async fn all(stream: &mut UnixStream) -> Vec<u8> {
    let mut read = Vec::new();
    // A side that closes without having read all gives an error after the last byte.
    let _ = timeout(LONG, stream.read_to_end(&mut read))
        .await
        .expect("it is not closed");
    read
}

mod calls;
mod ends;
mod opening;
mod watches;
