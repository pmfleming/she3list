//! The client against a daemon that speaks frames and that the test plays itself, frame by
//! frame, over a real socket.

use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use client::socket::{
    Answer, ApiName, Arrived, Body, CannotRead, Ended, Event, Fingerprint, FrameReader, FromCaller,
    Mismatch, Never, NotDone, OPENING_BYTES, Opening, Outgoing, Refused, Secret,
};
use client::{
    AskError, FrameClient, Limits, NotSent, Presence, Subscription, Unknown, Update, Why,
};
use futures_lite::future::{block_on, or};
use sample_api::lamp::{Changed, Get, Lamp, Set};
use sample_api::safe::{self, Door, NotOpened, Open};
use sample_api::{OPENING, SampleDaemon};
use serde::Serialize;
use serde::de::DeserializeOwned;

const LONG: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_millis(100);
/// It may be seen nowhere.
const PASSPHRASE: &str = "correct horse battery staple";

type Client = FrameClient<SampleDaemon>;

/// The place where a daemon may listen.
struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        listen_to_the_log();
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let folder = tempfile::Builder::new().prefix("cf-").tempdir_in("/tmp");
        Self(folder.unwrap())
    }

    fn path(&self) -> PathBuf {
        self.0.path().join("sample.sock")
    }

    fn listen(&self) -> UnixListener {
        let _ = std::fs::remove_file(self.path());
        UnixListener::bind(self.path()).unwrap()
    }

    fn client(&self) -> Client {
        self.client_with(quick())
    }

    fn client_with(&self, limits: Limits) -> Client {
        let (client, work) = FrameClient::new(SampleDaemon, self.path(), limits);
        std::thread::spawn(move || block_on(work));
        client
    }
}

fn quick() -> Limits {
    Limits {
        first_pause: 10,
        longest_pause: 20,
        ..Limits::default()
    }
}

/// The daemon's side of one connection.
struct Peer {
    stream: UnixStream,
    frames: FrameReader<FromCaller>,
    rest: Vec<u8>,
}

fn accept(listener: &UnixListener) -> UnixStream {
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(LONG)).unwrap();
    stream.set_write_timeout(Some(LONG)).unwrap();
    stream
}

fn body(value: &impl Serialize) -> Body {
    Body::write(value, u32::MAX).unwrap()
}

impl Peer {
    fn accept(listener: &UnixListener) -> Self {
        let mut stream = accept(listener);
        let mut theirs = [0; OPENING_BYTES];
        stream.read_exact(&mut theirs).unwrap();
        OPENING.check(&theirs).unwrap();
        stream.write_all(&OPENING.encode()).unwrap();
        Self {
            stream,
            frames: FrameReader::new(),
            rest: Vec::new(),
        }
    }

    /// `None` when nothing came in time or the client has gone.
    fn next(&mut self) -> Option<(FromCaller, Body)> {
        loop {
            let mut bytes = self.rest.as_slice();
            let arrived = self.frames.feed(&mut bytes, |_| Some(u32::MAX)).unwrap();
            self.rest = bytes.to_vec();
            if let Some(Arrived::Frame { header, body }) = arrived {
                return Some((header, body));
            }
            let mut part = [0; 4096];
            match self.stream.read(&mut part) {
                Ok(0) => return None,
                Ok(count) => self.rest = part[..count].to_vec(),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn call<T: DeserializeOwned>(&mut self, wanted: u16) -> (u64, T) {
        match self.next() {
            Some((FromCaller::Call { number, method }, body)) if method == wanted => {
                (number, body.read().unwrap())
            }
            other => panic!("{other:?}"),
        }
    }

    fn watch(&mut self) -> u64 {
        match self.next() {
            Some((FromCaller::Watch { number, stream }, _)) if stream == NUMBER_OF_CHANGED => {
                number
            }
            other => panic!("{other:?}"),
        }
    }

    fn stop(&mut self, number: u64) {
        let stop = self.next().map(|it| it.0);
        assert_eq!(stop, Some(FromCaller::Stop { number }));
    }

    /// Nothing comes for a while.
    fn is_quiet(&mut self) {
        self.stream.set_read_timeout(Some(SOON)).unwrap();
        let next = self.next();
        self.stream.set_read_timeout(Some(LONG)).unwrap();
        assert!(next.is_none(), "{next:?}");
    }

    fn send(&mut self, frame: &Outgoing) {
        self.stream.write_all(&frame.parts().concat()).unwrap();
    }

    fn answer<R: Serialize, E: Serialize>(&mut self, number: u64, answer: &Answer<R, E>) {
        self.send(&Outgoing::answer(number, body(answer)));
    }

    fn lamp(&mut self, number: u64, percent: u8) {
        self.send(&Outgoing::event(number, body(&Event::State(lamp(percent)))));
    }

    fn door(&mut self, number: u64, door: Door) {
        self.send(&Outgoing::event(number, body(&Event::State(door))));
    }

    fn ended<E: Serialize>(&mut self, number: u64, ended: &Ended<E>) {
        self.send(&Outgoing::ended(number, body(ended)));
    }

    /// A call goes through as if nothing had been.
    fn is_well(&mut self, client: &Client) {
        let asked = client.call::<Get>(&(), LONG);
        let (number, ()) = self.call(0);
        self.answer::<_, Never>(number, &Ok(lamp(1)));
        assert_eq!(wait(asked), Ok(lamp(1)));
    }
}

const NUMBER_OF_CHANGED: u16 = <Changed as client::api::Watch>::NUMBER;
const NUMBER_OF_OPEN: u16 = <Open as client::api::Call>::NUMBER;

fn lamp(percent: u8) -> Lamp {
    Lamp {
        on: percent > 0,
        percent,
        seconds_left: None,
    }
}

fn opening() -> safe::Opening {
    safe::Opening {
        passphrase: Secret::new(PASSPHRASE.into()),
        drawer: None,
    }
}

/// Fails the test instead of waiting for ever.
fn wait<T>(work: impl Future<Output = T>) -> T {
    block_on(or(async { Some(work.await) }, async {
        async_io::Timer::after(LONG).await;
        None
    }))
    .expect("nothing came")
}

type Updates<E> = Subscription<E, AskError<Never>>;

fn next<E, R>(updates: &mut Subscription<E, R>) -> Option<Update<E, R>> {
    wait(updates.next())
}

fn began(updates: &mut Updates<Lamp>, percent: u8) {
    assert_eq!(next(updates), Some(Update::Began));
    assert_eq!(next(updates), Some(Update::Event(lamp(percent))));
}

fn becomes(client: &Client, wanted: &Presence) {
    let mut presences = client.presences();
    wait(async { while presences.next().await.as_ref() != Some(wanted) {} });
}

/// All that this program logs, by the client and by everything it uses.
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn listen_to_the_log() {
    struct Listening;
    impl log::Log for Listening {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            let mut lines = LOG.lock().unwrap_or_else(PoisonError::into_inner);
            lines.push(format!("{} {}", record.level(), record.args()));
        }
        fn flush(&self) {}
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&Listening).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
}

fn logged(text: &str) -> usize {
    let lines = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    lines.iter().filter(|line| line.contains(text)).count()
}

#[test]
fn answers_find_their_questions_in_any_order_and_numbers_go_up() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let first = client.call::<Get>(&(), LONG);
    let second = client.call::<Set>(&lamp(7), LONG);
    let mut peer = Peer::accept(&listener);
    let (one, ()) = peer.call(0);
    let (two, set) = peer.call::<Lamp>(1);
    assert_eq!((one, two, set), (1, 2, lamp(7)));
    peer.answer::<_, Never>(two, &Ok(()));
    assert_eq!(wait(second), Ok(()));
    peer.answer::<_, Never>(one, &Ok(lamp(3)));
    assert_eq!(wait(first), Ok(lamp(3)));
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn refusals_are_types_and_say_whether_anything_happened() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    let mut asks = |answer: Body| {
        let asked = client.call::<Open>(&opening(), LONG);
        let (number, sent) = peer.call::<safe::Opening>(NUMBER_OF_OPEN);
        assert_eq!(sent.passphrase.reveal_secret(), PASSPHRASE);
        peer.send(&Outgoing::answer(number, answer));
        wait(asked).unwrap_err()
    };
    let wrong = Refused::Said(NotOpened::Wrong { tries_left: 1 });
    let error = asks(body(&Answer::<(), _>::Err(wrong.clone())));
    assert!(!error.nothing_happened());
    assert_eq!(error, AskError::Refused(wrong));
    let error = asks(client::api::refusal(&Refused::NotDone(NotDone::Busy)));
    assert!(error.nothing_happened());
    assert_eq!(error, AskError::Refused(Refused::NotDone(NotDone::Busy)));
    let large = Refused::Unknown(client::socket::Unknown::TooLarge);
    assert_eq!(asks(body(&vec![0_u8; 5_000])), AskError::Refused(large));
    assert_eq!(asks(body(&9_u8)), AskError::Unreadable(CannotRead::Content));

    // What the daemon would not take is not sent.
    let long = safe::Opening {
        passphrase: Secret::new("x".repeat(5_000)),
        drawer: None,
    };
    let error = wait(client.call::<Open>(&long, LONG)).unwrap_err();
    assert_eq!(error, AskError::NotSent(NotSent::TooLarge));
    assert!(error.nothing_happened());
    peer.is_quiet();
}

#[test]
fn a_watch_begins_with_the_whole_state_on_every_connection() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut updates = client.watch::<Changed>(&());
    let mut peer = Peer::accept(&listener);
    let number = peer.watch();
    peer.lamp(number, 1);
    peer.lamp(number, 2);
    began(&mut updates, 1);
    assert_eq!(next(&mut updates), Some(Update::Event(lamp(2))));
    // What the daemon says itself of a slow reader.
    peer.send(&Outgoing::event(number, client::api::missed(4)));
    peer.lamp(number, 7);
    assert_eq!(next(&mut updates), Some(Update::Missed(4)));
    assert_eq!(next(&mut updates), Some(Update::Event(lamp(7))));

    drop(peer);
    assert_eq!(next(&mut updates), Some(Update::Away(Why::Closed)));
    let mut peer = Peer::accept(&listener);
    let number = peer.watch();
    peer.lamp(number, 8);
    began(&mut updates, 8);

    drop(updates);
    peer.stop(number);
    // One was under way, and it does no harm.
    peer.lamp(number, 9);
    peer.ended::<Never>(number, &Ended::Stopped);
    peer.is_well(&client);
}

#[test]
fn a_request_that_nobody_waits_for_is_stopped() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        in_flight: 1,
        ..quick()
    });
    let mut peer = Peer::accept(&listener);
    let late = client.call::<Get>(&(), SOON);
    let (number, ()) = peer.call(0);
    assert_eq!(wait(late), Err(AskError::Unknown(Unknown::TimedOut)));
    peer.stop(number);
    // The daemon still has it, until it says otherwise.
    let dropped = client.call::<Get>(&(), LONG);
    peer.is_quiet();
    peer.ended::<Never>(number, &Ended::Stopped);
    let (number, ()) = peer.call(0);
    drop(dropped);
    peer.stop(number);
    // The answer has crossed with the stop.
    peer.answer::<_, Never>(number, &Ok(lamp(1)));
    peer.is_well(&client);
    // One that was not sent is not sent.
    let first = client.call::<Get>(&(), LONG);
    drop(client.call::<Set>(&lamp(1), LONG));
    let (number, ()) = peer.call(0);
    peer.answer::<_, Never>(number, &Ok(lamp(1)));
    assert!(wait(first).is_ok());
    peer.is_well(&client);
}

fn answers_as(listener: &UnixListener, theirs: &[u8; OPENING_BYTES]) -> Vec<u8> {
    let mut stream = accept(listener);
    stream.write_all(theirs).unwrap();
    let mut sent = Vec::new();
    stream.read_to_end(&mut sent).unwrap();
    sent
}

fn nobody_comes(listener: &UnixListener, time: Duration) {
    listener.set_nonblocking(true).unwrap();
    let end = Instant::now() + time;
    while Instant::now() < end {
        let error = listener.accept().expect_err("it tries again");
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        std::thread::sleep(Duration::from_millis(5));
    }
    listener.set_nonblocking(false).unwrap();
}

fn of_another_build() -> [u8; OPENING_BYTES] {
    Opening {
        fingerprint: Fingerprint::from_bytes([1; 32]),
        ..OPENING
    }
    .encode()
}

#[test]
fn each_mismatch_is_told_as_a_type_and_nothing_is_asked() {
    let other_api = Opening {
        name: ApiName::new("other-api"),
        ..OPENING
    };
    for (theirs, mismatch, words) in [
        ([b'{'; OPENING_BYTES], Mismatch::NotOurs, "something else"),
        (other_api.encode(), Mismatch::OtherApi, "another daemon"),
        (of_another_build(), Mismatch::OtherBuild, "different builds"),
    ] {
        let place = Place::new();
        let listener = place.listen();
        let client = place.client();
        let mut updates = client.watch::<Changed>(&());
        let asked = client.call::<Get>(&(), LONG);
        assert_eq!(answers_as(&listener, &theirs), OPENING.encode());
        let why = Why::Mismatch(mismatch);
        assert!(why.to_string().contains(words), "{why}");
        let error = wait(asked).unwrap_err();
        assert_eq!(error, AskError::NotSent(NotSent::Away(why.clone())));
        assert_eq!(error.away(), Some(&why));
        assert_eq!(next(&mut updates), Some(Update::Away(why.clone())));
        assert_eq!(client.presence(), Presence::Away(why));
    }
}

/// With pauses of 10 to 20 milliseconds, a loop would come thirty times.
#[test]
fn another_build_is_not_tried_again_until_it_is_another_daemon() {
    // No other test has this one, because all of them share the log.
    let seven = Opening {
        fingerprint: Fingerprint::from_bytes([7; 32]),
        ..OPENING
    }
    .encode();
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    answers_as(&listener, &seven);
    let away = Presence::Away(Why::Mismatch(Mismatch::OtherBuild));
    becomes(&client, &away);
    nobody_comes(&listener, 6 * SOON);
    // Something else in the folder is no reason either.
    std::fs::write(place.0.path().join("other"), "").unwrap();
    nobody_comes(&listener, SOON);
    // And somebody who asks does not change it.
    client.hurry();
    nobody_comes(&listener, 4 * SOON);
    assert_eq!(client.presence(), away);
    // A new daemon that is the same old build gets one attempt.
    let listener = place.listen();
    answers_as(&listener, &seven);
    nobody_comes(&listener, 2 * SOON);
    let fingerprints = (OPENING.fingerprint, "07".repeat(32));
    let line = format!(
        "its fingerprint is {1}, and the one of the shell {0}",
        fingerprints.0, fingerprints.1
    );
    assert_eq!(logged(&line), 1, "once for both");

    // The right one comes.
    let listener = place.listen();
    let mut peer = Peer::accept(&listener);
    becomes(&client, &Presence::Here);
    peer.is_well(&client);
}

#[test]
fn a_daemon_of_another_build_that_goes_is_gone() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    answers_as(&listener, &of_another_build());
    becomes(
        &client,
        &Presence::Away(Why::Mismatch(Mismatch::OtherBuild)),
    );
    drop(listener);
    std::fs::remove_file(place.path()).unwrap();
    becomes(&client, &Presence::Away(Why::NotRunning));
}

#[test]
fn a_daemon_that_does_not_say_who_it_is_is_silent() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        opening: 50,
        ..quick()
    });
    // It reads lines of JSON, and waits for the end of the first.
    let waiting = accept(&listener);
    becomes(&client, &Presence::Away(Why::Silent));
    drop(waiting);
    // That can pass, so it is tried again.
    let mut peer = Peer::accept(&listener);
    peer.is_well(&client);
}

#[test]
fn what_is_no_frame_or_was_never_asked_for_ends_the_connection() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let never = |number| Outgoing::answer(number, body(&0_u8)).parts().concat();
    for (bytes, words) in [
        (vec![0xff; 15], "no known kind"),
        (never(2), "never used"),
        (never(0), "never used"),
        (
            Outgoing::ended(1, body(&0_u8)).parts().concat(),
            "another kind of frame",
        ),
    ] {
        let mut peer = Peer::accept(&listener);
        becomes(&client, &Presence::Here);
        let asked = client.call::<Get>(&(), LONG);
        assert_eq!(peer.call::<()>(0).0, 1);
        peer.stream.write_all(&bytes).unwrap();
        let error = wait(asked).unwrap_err();
        let Some(Why::Broken(why)) = error.away() else {
            panic!("{error:?}");
        };
        assert!(why.contains(words), "{why}");
        assert!(matches!(error, AskError::Unknown(Unknown::Lost(_))));
    }
}

#[test]
fn a_reader_that_is_too_slow_is_told_once_and_begins_anew_when_it_reads() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        events: 4,
        ..quick()
    });
    let mut updates = client.watch::<Changed>(&());
    let mut peer = Peer::accept(&listener);
    let first = peer.watch();
    for percent in 1..=4 {
        peer.lamp(first, percent);
    }
    peer.stop(first);
    // More that was under way is not told of, and as long as it does not read, nothing is
    // asked for.
    peer.lamp(first, 5);
    peer.ended::<Never>(first, &Ended::Stopped);
    peer.is_quiet();
    assert_eq!(next(&mut updates), Some(Update::Began));
    assert_eq!(next(&mut updates), Some(Update::Missed(4)));
    let second = peer.watch();
    assert!(second > first);
    peer.lamp(second, 6);
    assert_eq!(next(&mut updates), Some(Update::Event(lamp(6))));
    peer.lamp(second, 7);
    assert_eq!(next(&mut updates), Some(Update::Event(lamp(7))));
}

#[test]
fn a_watch_ends_as_the_daemon_says() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    let mut updates = client.watch::<Changed>(&());
    let number = peer.watch();
    peer.lamp(number, 1);
    began(&mut updates, 1);
    // For good.
    peer.ended::<Never>(number, &Ended::Finished);
    assert_eq!(next(&mut updates), None);
    drop(updates);
    peer.is_quiet();

    // With a reason, before it began: it is told, and asked for again after a while.
    let mut updates = client.watch::<Changed>(&());
    let number = peer.watch();
    let busy = || Refused::<Never>::NotDone(NotDone::Busy);
    peer.ended(number, &Ended::Refused(busy()));
    let refused = Some(Update::Refused(AskError::Refused(busy())));
    assert_eq!(next(&mut updates), refused);
    peer.is_quiet();
    let number = peer.watch();
    peer.lamp(number, 2);
    began(&mut updates, 2);
    // Because the daemon goes: that is told once, by its absence.
    peer.ended::<Never>(number, &Ended::Closing);
    drop(peer);
    assert_eq!(next(&mut updates), Some(Update::Away(Why::Closed)));
}

#[test]
fn an_event_of_no_use_is_told_and_the_watch_begins_anew() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    let mut updates = client.watch::<Changed>(&());
    let number = peer.watch();
    peer.lamp(number, 1);
    began(&mut updates, 1);
    peer.send(&Outgoing::event(number, body(&9_u8)));
    let error = AskError::Unreadable(CannotRead::Content);
    assert_eq!(next(&mut updates), Some(Update::Refused(error)));
    peer.stop(number);
    peer.ended::<Never>(number, &Ended::Stopped);
    let number = peer.watch();
    // Also the first of them.
    peer.send(&Outgoing::event(number, body(&Event::<Never>::Missed(1))));
    let error = AskError::Unreadable(CannotRead::Content);
    assert_eq!(next(&mut updates), Some(Update::Refused(error)));
    peer.stop(number);
    peer.ended::<Never>(number, &Ended::Stopped);
    peer.is_well(&client);
}

#[test]
fn work_that_goes_on_is_told_after_the_answer_until_it_ends() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    let turning = Door::Turning { percent: 5 };
    let opened = |peer: &mut Peer| {
        let (number, _) = peer.call::<safe::Opening>(NUMBER_OF_OPEN);
        peer.answer::<_, NotOpened>(number, &Ok(()));
        number
    };

    let (asked, mut doors) = client.call_then::<Open>(&opening(), LONG);
    let number = opened(&mut peer);
    peer.door(number, turning);
    assert_eq!(wait(asked), Ok(()));
    assert_eq!(next(&mut doors), Some(Update::Began));
    assert_eq!(next(&mut doors), Some(Update::Event(turning)));
    peer.door(number, Door::Open);
    peer.ended::<NotOpened>(number, &Ended::Finished);
    assert_eq!(next(&mut doors), Some(Update::Event(Door::Open)));
    assert_eq!(next(&mut doors), None);

    // Nothing follows a refusal.
    let (asked, mut doors) = client.call_then::<Open>(&opening(), LONG);
    let (number, _) = peer.call::<safe::Opening>(NUMBER_OF_OPEN);
    let locked = Refused::Said(NotOpened::Locked { seconds: None });
    peer.answer::<(), _>(number, &Err(locked.clone()));
    assert_eq!(wait(asked), Err(AskError::Refused(locked)));
    assert_eq!(next(&mut doors), None);

    // Whoever does not want the rest does not get it: who drops it, and who never asked.
    let (asked, doors) = client.call_then::<Open>(&opening(), LONG);
    let number = opened(&mut peer);
    assert_eq!(wait(asked), Ok(()));
    drop(doors);
    peer.stop(number);
    peer.ended::<NotOpened>(number, &Ended::Stopped);
    let asked = client.call::<Open>(&opening(), LONG);
    let number = opened(&mut peer);
    assert_eq!(wait(asked), Ok(()));
    peer.door(number, turning);
    peer.stop(number);
    peer.door(number, turning);
    peer.ended::<NotOpened>(number, &Ended::Stopped);
    peer.is_well(&client);

    // It ends with the connection, and with an answer that nobody waits for.
    let (asked, mut doors) = client.call_then::<Open>(&opening(), LONG);
    opened(&mut peer);
    assert_eq!(wait(asked), Ok(()));
    drop(peer);
    assert_eq!(next(&mut doors), Some(Update::Away(Why::Closed)));
    assert_eq!(next(&mut doors), None);
    let _peer = Peer::accept(&listener);
    becomes(&client, &Presence::Here);
    let (asked, mut doors) = client.call_then::<Open>(&opening(), LONG);
    drop(asked);
    assert_eq!(next(&mut doors), None);
}

#[test]
fn what_follows_an_answer_and_is_not_read_ends() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        events: 3,
        ..quick()
    });
    let mut peer = Peer::accept(&listener);
    let (asked, mut doors) = client.call_then::<Open>(&opening(), LONG);
    let (number, _) = peer.call::<safe::Opening>(NUMBER_OF_OPEN);
    peer.answer::<_, NotOpened>(number, &Ok(()));
    assert_eq!(wait(asked), Ok(()));
    for _ in 0..3 {
        peer.door(number, Door::Stuck);
    }
    peer.stop(number);
    assert_eq!(next(&mut doors), Some(Update::Began));
    assert_eq!(next(&mut doors), Some(Update::Missed(3)));
    assert_eq!(next(&mut doors), None);
}

#[test]
fn everything_ends_with_its_owner() {
    let place = Place::new();
    let listener = place.listen();
    let (client, work) = FrameClient::new(SampleDaemon, place.path(), quick());
    let working = std::thread::spawn(move || block_on(work));
    let mut peer = Peer::accept(&listener);
    let updates = client.watch::<Changed>(&());
    peer.watch();
    drop(client);
    peer.is_quiet();
    drop(updates);
    working.join().unwrap();

    let (client, work) = FrameClient::new(SampleDaemon, place.path(), quick());
    let asked = client.call::<Get>(&(), LONG);
    let mut updates = client.watch::<Changed>(&());
    drop(work);
    assert_eq!(wait(asked), Err(AskError::NotSent(NotSent::Stopped)));
    assert_eq!(next(&mut updates), None);
}

/// Faults of all kinds, and the passphrase is in none of their words and in no line. It was
/// sent each time, so that the test would see it.
#[test]
fn nothing_of_a_secret_is_in_the_log_or_in_an_error() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut said = String::new();
    let secret = || Outgoing::answer(1, body(&PASSPHRASE)).parts().concat();
    let mut broken = secret();
    broken[4] = 9;
    for bytes in [secret(), broken, PASSPHRASE.as_bytes().to_vec()] {
        let mut peer = Peer::accept(&listener);
        becomes(&client, &Presence::Here);
        let asked = client.call::<Open>(&opening(), LONG);
        peer.call::<safe::Opening>(NUMBER_OF_OPEN);
        peer.stream.write_all(&bytes).unwrap();
        let error = wait(asked).unwrap_err();
        said += &format!("{error} {error:?} {client:?} ");
    }
    let mut peer = Peer::accept(&listener);
    let mut updates = client.watch::<Changed>(&());
    let number = peer.watch();
    peer.send(&Outgoing::event(number, body(&PASSPHRASE)));
    said += &format!("{:?}", next(&mut updates));
    let mut theirs = [b' '; OPENING_BYTES];
    theirs[..PASSPHRASE.len()].copy_from_slice(PASSPHRASE.as_bytes());
    drop(peer);
    answers_as(&listener, &theirs);
    let why = Why::Mismatch(Mismatch::NotOurs);
    becomes(&client, &Presence::Away(why));

    assert!(
        logged("is of no use") >= 2
            && logged(
                "ERROR sample-api cannot be used: not a socket of she3list; its fingerprint is none"
            ) >= 1
    );
    assert!(logged("sample-api is away: the connection broke") >= 1);
    for word in PASSPHRASE.split(' ') {
        assert!(!said.contains(word), "{said}");
        assert_eq!(logged(word), 0);
    }
}
