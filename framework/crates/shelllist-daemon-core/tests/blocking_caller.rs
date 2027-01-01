//! The blocking caller against a daemon that the test plays itself, byte by byte, over a
//! real socket in a temporary folder.
use std::{
    fs,
    io::{Read as _, Write as _},
    ops::ControlFlow,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use shelllist_daemon_core::{
    BlockingCaller, CallShape, CannotConnect, NoAnswer, WatchShape,
    socket::{
        Answer, ApiName, Arrived, BadFrame, Body, CannotWrite, Ended, Event, Fingerprint,
        FrameReader, FromCaller, Mismatch, NotDone, OPENING_BYTES, Opening, Outgoing, Refused,
        Unknown,
    },
};

const LONG: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_millis(100);

const fn opening(name: &str, build: u8) -> Opening {
    Opening {
        name: ApiName::new(name),
        fingerprint: Fingerprint::from_bytes([build; 32]),
    }
}
const OURS: Opening = opening("test-api", 1);

const DOUBLE: CallShape<u32, u32, String> = CallShape::new(7, 16, 64);
const COUNT: WatchShape<u8, u32, String> = WatchShape::new(3, 16, 64);

/// The socket of a daemon, and the thread that plays it.
struct Played {
    path: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl Played {
    fn new(play: impl FnOnce(UnixStream) + Send + 'static) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        // Not in the target folder: the path of a socket may have 107 bytes only.
        let path = Path::new("/tmp").join(format!("blocking-{}-{number}", std::process::id()));
        let listener = UnixListener::bind(&path).unwrap();
        let thread = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(LONG)).unwrap();
            play(stream);
        });
        Self {
            path,
            thread: Some(thread),
        }
    }

    fn connect(&self) -> Result<BlockingCaller, CannotConnect> {
        BlockingCaller::connect(&self.path, &OURS, LONG)
    }

    fn end(mut self) {
        self.thread.take().unwrap().join().unwrap();
    }
}

impl Drop for Played {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// A daemon after its opening.
struct Daemon {
    stream: UnixStream,
    frames: FrameReader<FromCaller>,
    rest: Vec<u8>,
}

impl Daemon {
    fn open(mut stream: UnixStream) -> Self {
        stream.write_all(&OURS.encode()).unwrap();
        let mut theirs = [0; OPENING_BYTES];
        stream.read_exact(&mut theirs).unwrap();
        OURS.check(&theirs).unwrap();
        Self {
            stream,
            frames: FrameReader::new(),
            rest: Vec::new(),
        }
    }

    fn read(&mut self) -> Option<(FromCaller, Body)> {
        loop {
            let mut bytes = self.rest.as_slice();
            let arrived = self.frames.feed(&mut bytes, |_| Some(1024)).unwrap();
            self.rest = bytes.to_vec();
            match arrived {
                Some(Arrived::Frame { header, body }) => return Some((header, body)),
                Some(other) => panic!("{other:?}"),
                None => {}
            }
            let mut part = [0; 64];
            let count = self.stream.read(&mut part).unwrap();
            if count == 0 {
                return None;
            }
            self.rest = part[..count].to_vec();
        }
    }

    fn send(&mut self, mut frame: Outgoing) {
        while !frame.is_done() {
            let part = frame.parts().concat();
            self.stream.write_all(&part).unwrap();
            frame.advance(part.len());
        }
    }

    fn answer(&mut self, number: u64, answer: &Answer<u32, String>) {
        self.send(Outgoing::answer(number, Body::write(answer, 64).unwrap()));
    }

    fn event(&mut self, number: u64, event: &Event<u32>) {
        self.send(Outgoing::event(number, Body::write(event, 64).unwrap()));
    }

    fn ended(&mut self, number: u64, ended: &Ended<String>) {
        self.send(Outgoing::ended(number, Body::write(ended, 64).unwrap()));
    }
}

#[test]
fn a_call_has_its_answer_and_the_numbers_go_up() {
    let played = Played::new(|stream| {
        let mut daemon = Daemon::open(stream);
        for number in 1..=2 {
            let (header, body) = daemon.read().unwrap();
            assert_eq!(header, FromCaller::Call { number, method: 7 });
            // Of a call that was given up, or invented.
            daemon.answer(99, &Ok(0));
            daemon.answer(number, &Ok(2 * body.read::<u32>().unwrap()));
        }
    });
    let mut caller = played.connect().unwrap();
    assert_eq!(caller.call(DOUBLE, &21, LONG), Ok(42));
    assert_eq!(caller.call(DOUBLE, &4, LONG), Ok(8));
    played.end();
}

#[test]
fn a_refusal_says_whether_anything_happened() {
    let refusals = [
        (Refused::Said(String::from("no")), false),
        (Refused::NotDone(NotDone::Busy), true),
        (Refused::Unknown(Unknown::Late), false),
    ];
    let answers = refusals.clone();
    let played = Played::new(move |stream| {
        let mut daemon = Daemon::open(stream);
        for (refused, _) in answers {
            let (header, _) = daemon.read().unwrap();
            let FromCaller::Call { number, .. } = header else {
                panic!("{header:?}");
            };
            daemon.answer(number, &Err(refused));
        }
        // Larger than the limit.
        let (_, _) = daemon.read().unwrap();
        let large = Body::write(&vec![0_u8; 100], 1024).unwrap();
        daemon.send(Outgoing::answer(4, large));
        assert!(daemon.read().is_none(), "more was sent");
    });
    let mut caller = played.connect().unwrap();
    for (refused, nothing) in refusals {
        let error = caller.call(DOUBLE, &1, LONG).unwrap_err();
        assert_eq!(error.nothing_happened(), nothing, "{error}");
        assert_eq!(error, NoAnswer::Refused(refused));
    }
    let error = caller.call(DOUBLE, &1, LONG).unwrap_err();
    assert_eq!(
        error,
        NoAnswer::Refused(Refused::Unknown(Unknown::TooLarge))
    );
    // This one never leaves the house.
    const NARROW: CallShape<Vec<u8>, u32, String> = CallShape::new(7, 4, 64);
    let error = caller.call(NARROW, &vec![0; 5], LONG).unwrap_err();
    assert_eq!(error, NoAnswer::Unwritable(CannotWrite::TooLarge));
    assert!(error.nothing_happened());
    drop(caller);
    played.end();
}

#[test]
fn a_watch_goes_on_until_the_daemon_ends_it() {
    let played = Played::new(|stream| {
        let mut daemon = Daemon::open(stream);
        let (header, part) = daemon.read().unwrap();
        assert_eq!(
            header,
            FromCaller::Watch {
                number: 1,
                stream: 3
            }
        );
        assert_eq!(part.read::<u8>(), Ok(9));
        daemon.event(1, &Event::State(1));
        daemon.event(1, &Event::Missed(4));
        // The time given is for the first event only.
        thread::sleep(2 * SOON);
        daemon.event(1, &Event::State(6));
        daemon.ended(1, &Ended::Finished);
    });
    let mut caller = played.connect().unwrap();
    let mut seen = Vec::new();
    let end = caller.watch(COUNT, &9, SOON, |event| {
        seen.push(event);
        ControlFlow::Continue(())
    });
    assert_eq!(end, Ok(Ended::Finished));
    assert_eq!(seen, [Event::State(1), Event::Missed(4), Event::State(6)]);
    played.end();
}

#[test]
fn a_watch_that_its_reader_ends_is_stopped() {
    let played = Played::new(|stream| {
        let mut daemon = Daemon::open(stream);
        daemon.read().unwrap();
        daemon.event(1, &Event::State(1));
        daemon.event(1, &Event::State(2));
        let (header, _) = daemon.read().unwrap();
        assert_eq!(header, FromCaller::Stop { number: 1 });
        // This one was under way.
        daemon.event(1, &Event::State(3));
        daemon.ended(1, &Ended::Stopped);
    });
    let mut caller = played.connect().unwrap();
    let mut seen = Vec::new();
    let end = caller.watch(COUNT, &9, LONG, |event| {
        seen.push(event);
        ControlFlow::Break(())
    });
    assert_eq!(end, Ok(Ended::Stopped));
    assert_eq!(seen, [Event::State(1)]);
    played.end();
}

#[test]
fn another_daemon_is_told_by_its_opening_and_asked_nothing() {
    let mut not_ours = [b'x'; OPENING_BYTES];
    not_ours[0] = b'{';
    for (theirs, mismatch) in [
        (not_ours, Mismatch::NotOurs),
        (opening("other-api", 1).encode(), Mismatch::OtherApi),
        (opening("test-api", 2).encode(), Mismatch::OtherBuild),
    ] {
        let played = Played::new(move |mut stream| {
            stream.write_all(&theirs).unwrap();
            let mut sent = Vec::new();
            stream.read_to_end(&mut sent).unwrap();
            assert_eq!(sent, OURS.encode(), "only the opening was sent");
        });
        let error = played.connect().err();
        assert_eq!(error, Some(CannotConnect::Mismatch(mismatch)));
        played.end();
    }
    let error = CannotConnect::Mismatch(Mismatch::OtherBuild).to_string();
    assert_eq!(error, "the daemon is from another build");
}

#[test]
fn whoever_does_not_say_who_it_is_is_given_up() {
    let missing = Path::new("/tmp/blocking-nobody-listens-here");
    let error = BlockingCaller::connect(missing, &OURS, LONG).err();
    assert_eq!(error, Some(CannotConnect::NotRunning));

    let begun = Instant::now();
    let silent = Played::new(|mut stream| {
        let _ = stream.read_to_end(&mut Vec::new());
    });
    let error = BlockingCaller::connect(&silent.path, &OURS, SOON).err();
    assert_eq!(error, Some(CannotConnect::Silent));
    assert!((SOON..LONG).contains(&begun.elapsed()));
    silent.end();

    let closing = Played::new(drop);
    assert_eq!(closing.connect().err(), Some(CannotConnect::Closed));
    closing.end();
}

#[test]
fn a_call_without_an_answer_may_have_happened() {
    let late = Played::new(|stream| {
        let mut daemon = Daemon::open(stream);
        daemon.read().unwrap();
        thread::sleep(3 * SOON);
        daemon.answer(1, &Ok(1));
        // The late one is not taken for the answer to this.
        daemon.read().unwrap();
        daemon.answer(2, &Ok(2));
    });
    let mut caller = late.connect().unwrap();
    let error = caller.call(DOUBLE, &1, SOON).unwrap_err();
    assert_eq!(error, NoAnswer::Late);
    assert!(!error.nothing_happened());
    assert_eq!(caller.call(DOUBLE, &1, LONG), Ok(2));
    late.end();

    // It goes in the middle: between two frames, inside of one, and after nonsense.
    for (last, expected) in [
        (&[][..], NoAnswer::Closed),
        (&[0, 0, 0][..], NoAnswer::BadFrame(BadFrame::CutShort)),
        (&[0xff; 15][..], NoAnswer::BadFrame(BadFrame::Kind)),
    ] {
        let gone = Played::new(move |stream| {
            let mut daemon = Daemon::open(stream);
            daemon.read().unwrap();
            daemon.stream.write_all(last).unwrap();
        });
        let mut caller = gone.connect().unwrap();
        for _ in 0..2 {
            let error = caller.call(DOUBLE, &1, LONG).unwrap_err();
            assert_eq!(error, expected, "and it is told again");
            assert!(!error.nothing_happened());
        }
        gone.end();
    }
}
