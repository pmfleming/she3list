//! The listener over a real socket in a temporary folder, against callers that the tests play
//! byte by byte, and against the blocking caller of the framework.
use std::{
    io::Write as _,
    ops::ControlFlow,
    path::PathBuf,
    sync::{Mutex, atomic::AtomicUsize},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    BlockingCaller, CannotConnect, NoAnswer,
    api::{Call as _, Daemon as Api, StreamPolicy},
    declare_api,
    socket::{
        Answer, ApiName, Arrived, Ended, Event, Fingerprint, FrameReader, FromDaemon, HEADER_BYTES,
        Header as _, Mismatch, Never, OPENING_BYTES, Outgoing, Secret,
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

/// The api of the tests. Its service has other policies than are said here.
const OURS: Opening = opening("test-api", 1);
const UNLOCK: u16 = test_api::Unlock::NUMBER;
const WORK: u16 = test_api::Work::NUMBER;
const START: u16 = test_api::Start::NUMBER;
const COUNT: u16 = test_api::Count::NUMBER;
const MOST: u32 = 256;

#[derive(Debug, Clone, Copy)]
pub struct TestDaemon;
impl Api for TestDaemon {
    const OPENING: Opening = OURS;
    const SOCKET: &'static str = "test";
}

mod test_api {
    use super::*;
    const SMALL: MethodPolicy = MethodPolicy {
        request_bytes: MOST as usize,
        result_bytes: MOST as usize,
        ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "test")
    };
    declare_api! {
        on: socket;
        daemons: [TestDaemon];
        table: 4;
        methods {
            Unlock {
                name: "unlock", params: super::Unlock, result: (), refuses: NotUnlocked,
                handler: unlock, policy: SMALL,
                example: super::Unlock { passphrase: Secret::new("made up".into()) },
            }
            /// The slow one.
            Work {
                name: "work", params: super::Work, result: Vec<u8>, handler: work, policy: SMALL,
                example: super::Work::Finish,
            }
            /// Goes on after its answer.
            Start {
                name: "start", params: super::Start, result: u8, refuses: NotUnlocked,
                then: Count, handler: start, policy: SMALL,
                example: super::Start::Go(Part::Numbers),
            }
        }
        streams {
            Count {
                name: "count", part: Part, part_example: Part::Numbers, state: (u64, Vec<u8>),
                refuses: NotWatched, handler: count,
                policy: StreamPolicy { part_bytes: MOST, event_bytes: MOST },
                example: (1, vec![]),
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Unlock {
    pub passphrase: Secret<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotUnlocked {
    Wrong,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Start {
    Go(Part),
    /// It says what follows, and then refuses.
    Refuse,
    /// It says nothing of what follows.
    Forget,
    /// What follows cannot be written.
    Large,
}

/// What the slow method does when it is let on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    Finish,
    Panic,
    /// More than an answer may have.
    Large,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    Numbers,
    /// Ends by itself after one event.
    Done,
    /// The newest value of a channel.
    Newest,
    /// 200 bytes, which never change.
    Wide,
    /// Its first state is larger than an event may be.
    Large,
    /// And this one grows too large.
    Grows,
    /// Refuses with a word of its own.
    Refuse,
    Panic(String),
    /// Never has a state.
    Silent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotWatched {
    NoSuchPart,
}

struct Service {
    execution: ExecutionMode,
    time: u32,
    at_once: usize,
    /// The stream that `start` is said to go on with.
    then: u16,
    /// How often the slow method was begun and ended.
    begun: AtomicUsize,
    ended: AtomicUsize,
    /// Lets one of them on.
    go: Notify,
    gone: Mutex<Vec<String>>,
    /// The most that its methods take.
    request_bytes: usize,
    /// How long the answer of the slow method is, if it is not as declared.
    answer_bytes: Option<usize>,
    /// How long a state takes.
    slow: Duration,
    numbers: broadcast::Sender<Arc<Body>>,
    newest: tokio::sync::watch::Sender<(u64, Vec<u8>)>,
    number: AtomicU64,
    watched: AtomicUsize,
}

impl Service {
    fn new() -> Self {
        Self {
            execution: ExecutionMode::Effect,
            time: 30_000,
            at_once: 8,
            then: COUNT,
            begun: AtomicUsize::new(0),
            ended: AtomicUsize::new(0),
            go: Notify::new(),
            gone: Mutex::default(),
            request_bytes: MOST as usize,
            answer_bytes: None,
            slow: Duration::ZERO,
            numbers: broadcast::channel(1_000).0,
            newest: tokio::sync::watch::Sender::default(),
            number: AtomicU64::new(0),
            watched: AtomicUsize::new(0),
        }
    }

    /// One event, encoded once. Its content is as long as asked for.
    fn count(&self, filling: usize) -> Arc<Body> {
        let number = self.number.fetch_add(1, Ordering::SeqCst) + 1;
        let event = Event::State((number, vec![0_u8; filling]));
        let event = Arc::new(body(&event));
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
            START => ("start", ExecutionMode::Operation),
            _ => return None,
        };
        let policy = MethodPolicy {
            request_bytes: self.request_bytes,
            ack_budget_ms: self.time,
            max_owner_in_flight: self.at_once,
            ..MethodPolicy::new(execution, Sensitivity::Effect, "test")
        };
        let then = (method == START).then_some(self.then);
        Some(ServedMethod::new(name, Some(policy), then))
    }

    fn stream(&self, stream: u16) -> Option<ServedStream> {
        let served = ServedStream {
            name: "count",
            part: MOST,
        };
        (stream == COUNT).then_some(served)
    }

    async fn call(&self, asker: Asker, method: u16, parameters: Body) -> Body {
        let method = test_api::Method::from_number(method).unwrap();
        match test_api::Request::read(method, &parameters) {
            Ok(request) => {
                let answer = request.answer(self, asker).await.unwrap_or_else(api::lost);
                let long = self
                    .answer_bytes
                    .filter(|_| method == test_api::Method::Work);
                long.map_or(answer, |long| {
                    body(&Ok::<_, Refused<Never>>(vec![7_u8; long]))
                })
            }
            Err(_) => api::refusal(&Refused::NotDone(NotDone::Unreadable)),
        }
    }

    async fn watch(&self, caller: &Caller, stream: u16, part: &Body) -> Result<Watched, Body> {
        let stream = test_api::Stream::from_number(stream).unwrap();
        match test_api::Watched::read(stream, part) {
            Ok(asked) => asked.begin(self, Asker::new(caller.clone())).await,
            Err(_) => Err(of_the_macro::not_begun(NotDone::Unreadable)),
        }
    }

    async fn gone(&self, caller: &Caller) {
        assert!(caller.is_gone());
        self.gone.lock().unwrap().push(caller.id().to_owned());
    }
}

impl test_api::Handler for Service {
    type Caller = Asker;

    async fn unlock(&self, asked: Unlock, _: Asker) -> Answer<(), NotUnlocked> {
        match asked.passphrase.reveal_secret().as_str() {
            PASSPHRASE => Ok(()),
            "" => panic!("what was sent: {PASSPHRASE}"),
            slow if slow.starts_with("slow") => {
                self.begun.fetch_add(1, Ordering::SeqCst);
                self.go.notified().await;
                Ok(())
            }
            _ => Err(Refused::Said(NotUnlocked::Wrong)),
        }
    }

    async fn work(&self, work: Work, _: Asker) -> Answer<Vec<u8>, Never> {
        struct Ends<'a>(&'a AtomicUsize);
        impl Drop for Ends<'_> {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let _ends = Ends(&self.ended);
        self.begun.fetch_add(1, Ordering::SeqCst);
        self.go.notified().await;
        let size = match work {
            Work::Finish => 3,
            Work::Large => MOST as usize,
            Work::Panic => panic!("in the middle"),
        };
        Ok(vec![7_u8; size])
    }

    async fn start(&self, start: Start, asker: Asker) -> Answer<u8, NotUnlocked> {
        let then = match &start {
            Start::Go(part) => part,
            Start::Refuse => &Part::Numbers,
            Start::Forget => return Ok(5),
            Start::Large => &Part::Panic("x".repeat(MOST as usize)),
        };
        asker.follow::<test_api::Start>(then);
        match start {
            Start::Refuse => Err(Refused::Said(NotUnlocked::Wrong)),
            _ => Ok(5),
        }
    }

    async fn count(&self, part: Part, _: Asker) -> Answer<States<test_api::Count>, NotWatched> {
        self.watched.fetch_add(1, Ordering::SeqCst);
        sleep(self.slow).await;
        // Before the state is read, so that nothing falls between the two.
        let changes = self.numbers.subscribe();
        let now = (self.number.load(Ordering::SeqCst), Vec::new());
        match part {
            Part::Numbers => States::following(&now, changes),
            Part::Done => States::new(&now, futures::stream::iter([(99, vec![0])])),
            Part::Newest => {
                let values = self.newest.subscribe();
                // One comes before the state is read.
                self.newest.send_modify(|(number, _)| *number += 1);
                States::of(values)
            }
            Part::Wide => States::new(&(0, vec![0; 200]), futures::stream::pending()),
            Part::Large => States::new(&(0, vec![0; MOST as usize]), futures::stream::empty()),
            Part::Grows => {
                let later = [(1, vec![0; MOST as usize]), (2, vec![])];
                States::new(&now, futures::stream::iter(later))
            }
            Part::Refuse => Err(Refused::Said(NotWatched::NoSuchPart)),
            Part::Panic(text) => panic!("{text}"),
            Part::Silent => future::pending().await,
        }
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
        self.caller_if_there_is_room().await.unwrap()
    }

    async fn caller_if_there_is_room(&self) -> Option<Peer> {
        let mut stream = self.stream().await;
        let mut theirs = [0; OPENING_BYTES];
        // One that is turned away may be closed before it has written.
        stream.write_all(&OURS.encode()).await.ok()?;
        stream.read_exact(&mut theirs).await.ok()?;
        OURS.check(&theirs).unwrap();
        Some(Peer {
            stream,
            frames: FrameReader::new(),
            unread: Vec::new(),
        })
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

    async fn start(&mut self, number: u64, start: &Start) {
        self.send(Outgoing::call(number, START, body(start))).await;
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

mod bounds;
mod calls;
mod ends;
mod goes_on;
mod opening;
mod watches;
