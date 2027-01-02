use std::{fmt::Debug, sync::Arc};

use proptest::prelude::*;
use shelllist_daemon_core::socket::{
    Arrived, BadFrame, Body, FrameReader, FromCaller, FromDaemon, HEADER_BYTES, Header, Outgoing,
};

fn from_caller() -> impl Strategy<Value = FromCaller> {
    (0..3, any::<u64>(), any::<u16>()).prop_map(|(kind, number, target)| match kind {
        0 => FromCaller::Call {
            number,
            method: target,
        },
        1 => FromCaller::Watch {
            number,
            stream: target,
        },
        _ => FromCaller::Stop { number },
    })
}

fn from_daemon() -> impl Strategy<Value = FromDaemon> {
    (0..3, any::<u64>()).prop_map(|(kind, number)| match kind {
        0 => FromDaemon::Answer { number },
        1 => FromDaemon::Event { number },
        _ => FromDaemon::Ended { number },
    })
}

/// Any bytes, but with a kind and zeros that often fit, so that many are accepted.
fn headers() -> impl Strategy<Value = [u8; HEADER_BYTES]> {
    (
        any::<[u8; HEADER_BYTES]>(),
        prop_oneof![8 => 0..8_u8, 1 => any::<u8>()],
        any::<[bool; 3]>(),
    )
        .prop_map(|(mut bytes, kind, [no_length, no_high, no_low])| {
            bytes[4] = kind;
            if no_length {
                bytes[..4].fill(0);
            }
            if no_high {
                bytes[5] = 0;
            }
            if no_low {
                bytes[6] = 0;
            }
            bytes
        })
}

fn written_then_read<H: Header>(header: H, length: u32) -> Result<(), TestCaseError> {
    match header.encode(length) {
        Some(bytes) => prop_assert_eq!(H::decode(&bytes), Ok((header, length))),
        None => {
            let shown = format!("{header:?}");
            prop_assert!(length > 0 && shown.starts_with("Stop"));
        }
    }
    Ok(())
}

fn read_then_written<H: Header>(bytes: &[u8; HEADER_BYTES]) -> Result<bool, TestCaseError> {
    let Ok((header, length)) = H::decode(bytes) else {
        return Ok(false);
    };
    prop_assert_eq!(header.encode(length), Some(*bytes));
    Ok(true)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_header_is_read_as_it_was_written(
        caller in from_caller(),
        daemon in from_daemon(),
        length in prop_oneof![Just(0), any::<u32>()],
    ) {
        written_then_read(caller, length)?;
        written_then_read(daemon, length)?;
    }

    #[test]
    fn no_other_header_is_accepted(bytes in headers()) {
        let caller = read_then_written::<FromCaller>(&bytes)?;
        let daemon = read_then_written::<FromDaemon>(&bytes)?;
        prop_assert!(!(caller && daemon), "a frame has one direction");
    }

    #[test]
    fn any_cut_of_the_stream_gives_the_same_frames(
        sent in prop::collection::vec((from_caller(), prop::collection::vec(any::<u8>(), 0..40)), 0..8),
        cuts in prop::collection::vec(1..30_usize, 1..40),
    ) {
        let stream: Vec<u8> = sent.iter().flat_map(|(header, body)| frame(*header, body)).collect();
        let mut whole = FrameReader::new();
        let expected = drain(&mut whole, &stream, limit).unwrap();
        prop_assert_eq!(whole.finish(), Ok(()));
        prop_assert_eq!(expected.len(), sent.len());

        let mut reader = FrameReader::new();
        let mut seen = Vec::new();
        let (mut rest, mut cuts) = (stream.as_slice(), cuts.iter().cycle());
        while !rest.is_empty() {
            let cut = *cuts.next().unwrap();
            let (part, later) = rest.split_at(cut.min(rest.len()));
            seen.extend(drain(&mut reader, part, limit).unwrap());
            prop_assert!(drain(&mut reader, &[], limit).unwrap().is_empty());
            rest = later;
        }
        prop_assert_eq!(reader.finish(), Ok(()));
        prop_assert_eq!(seen, expected);
    }
}

#[test]
fn the_random_headers_are_of_both_sorts() {
    use proptest::{strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    let accepted = (0..500)
        .filter(|_| {
            let bytes = headers().new_tree(&mut runner).unwrap().current();
            FromCaller::decode(&bytes).is_ok() || FromDaemon::decode(&bytes).is_ok()
        })
        .count();
    assert!((50..450).contains(&accepted), "{accepted} of 500");
}

/// Odd methods are not served. Everything else may have 20 bytes.
fn limit(header: &FromCaller) -> Option<u32> {
    match header {
        FromCaller::Call { method, .. } if method % 2 == 1 => None,
        _ => Some(20),
    }
}

fn frame(header: impl Header, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).unwrap();
    match header.encode(length) {
        Some(head) => [&head, body].concat(),
        None => header.encode(0).unwrap().into(),
    }
}

/// Everything that comes out of these bytes, as text with the bytes of the bodies.
fn drain<H: Header>(
    reader: &mut FrameReader<H>,
    mut bytes: &[u8],
    limit: impl Fn(&H) -> Option<u32>,
) -> Result<Vec<String>, BadFrame> {
    let mut all = Vec::new();
    while let Some(arrived) = reader.feed(&mut bytes, &limit)? {
        all.push(match arrived {
            Arrived::Frame { header, body } => format!("{header:?} {:?}", body.bytes()),
            other => format!("{other:?}"),
        });
    }
    assert!(bytes.is_empty(), "`None` means that all was taken");
    Ok(all)
}

const CALL: FromCaller = FromCaller::Call {
    number: 0x0102_0304_0506_0708,
    method: 0x0a0b,
};
const STOP: FromCaller = FromCaller::Stop { number: 1 };

#[test]
fn the_form_of_a_header() {
    assert_eq!(
        CALL.encode(0x0c0d).unwrap(),
        [0, 0, 0x0c, 0x0d, 1, 0x0a, 0x0b, 1, 2, 3, 4, 5, 6, 7, 8]
    );
    let number = 9;
    let kind = |header: [u8; HEADER_BYTES]| header[4];
    assert_eq!(
        [
            kind(FromCaller::Watch { number, stream: 0 }.encode(0).unwrap()),
            kind(FromCaller::Stop { number }.encode(0).unwrap()),
            kind(FromDaemon::Answer { number }.encode(0).unwrap()),
            kind(FromDaemon::Event { number }.encode(0).unwrap()),
            kind(FromDaemon::Ended { number }.encode(0).unwrap()),
        ],
        [2, 3, 4, 5, 6]
    );
    assert_eq!(CALL.number(), 0x0102_0304_0506_0708);
}

#[test]
fn a_bad_frame_ends_the_stream() {
    let good = frame(CALL, b"abc");
    let with = |at: usize, byte: u8| {
        let mut bytes = frame(STOP, b"");
        bytes[at] = byte;
        bytes
    };
    for (bad, expected) in [
        (with(4, 0), BadFrame::Kind),
        (with(4, 4), BadFrame::Kind),
        (with(4, 7), BadFrame::Kind),
        (with(6, 1), BadFrame::Target),
        (with(3, 1), BadFrame::Body),
    ] {
        let mut reader = FrameReader::new();
        let stream = [&good[..], &bad, &good].concat();
        let mut rest = stream.as_slice();
        let most = |_: &FromCaller| Some(20);
        assert!(matches!(
            reader.feed(&mut rest, most),
            Ok(Some(Arrived::Frame { .. }))
        ));
        assert_eq!(reader.feed(&mut rest, most).unwrap_err(), expected);
        // The good frame behind it is not looked at.
        assert_eq!(rest, good);
        assert_eq!(reader.feed(&mut rest, most).unwrap_err(), expected);
        assert_eq!(rest, good);
        assert_eq!(reader.finish(), Err(expected));
    }
    let event = frame(FromDaemon::Event { number: 1 }, b"");
    let mut bytes = event.clone();
    bytes[5] = 1;
    let mut reader = FrameReader::<FromDaemon>::new();
    assert_eq!(
        drain(&mut reader, &bytes, |_| Some(1)),
        Err(BadFrame::Target)
    );
}

#[test]
fn a_stream_ends_only_between_frames() {
    let stream = frame(CALL, b"abc");
    for cut in 0..=stream.len() {
        let mut reader = FrameReader::<FromCaller>::new();
        drain(&mut reader, &stream[..cut], |_| Some(3)).unwrap();
        let whole = cut == 0 || cut == stream.len();
        assert_eq!(reader.finish().is_ok(), whole, "after {cut} bytes");
        // Skipped bytes have to come too.
        let mut reader = FrameReader::<FromCaller>::new();
        drain(&mut reader, &stream[..cut], |_| Some(2)).unwrap();
        assert_eq!(
            reader.finish(),
            if whole {
                Ok(())
            } else {
                Err(BadFrame::CutShort)
            }
        );
    }
}

#[test]
fn a_frame_over_the_limit_is_told_from_its_header_and_skipped() {
    let mut reader = FrameReader::<FromCaller>::new();
    let head = CALL.encode(u32::MAX).unwrap();
    // Not one byte of the body is there yet.
    let arrived = reader.feed(&mut head.as_slice(), |_| Some(1000)).unwrap();
    assert!(
        matches!(
            arrived,
            Some(Arrived::TooLarge {
                header: CALL,
                length: u32::MAX,
                most: 1000
            })
        ),
        "{arrived:?}"
    );

    let mut reader = FrameReader::new();
    let stream = [frame(CALL, &[1; 21]), frame(STOP, b""), frame(CALL, &[2])].concat();
    let limit = |header: &FromCaller| match header {
        FromCaller::Call { .. } => Some(20),
        _ => None,
    };
    let all = drain(&mut reader, &stream, limit).unwrap();
    assert_eq!(all.len(), 3);
    assert!(all[0].starts_with("TooLarge"), "{}", all[0]);
    assert!(all[1].starts_with("Unexpected"), "{}", all[1]);
    assert!(all[2].ends_with("[2]"), "{}", all[2]);
}

#[test]
fn the_limit_is_asked_once_and_counts_exactly() {
    let asked = std::cell::Cell::new(0);
    let limit = |_: &FromCaller| {
        asked.set(asked.get() + 1);
        Some(3)
    };
    let mut reader = FrameReader::new();
    for byte in frame(CALL, b"abc") {
        drain(&mut reader, &[byte], limit).unwrap();
    }
    assert_eq!((asked.get(), reader.finish()), (1, Ok(())));
    let all = drain(&mut reader, &frame(CALL, b"abcd"), limit).unwrap();
    assert!(all[0].starts_with("TooLarge"), "{}", all[0]);
}

#[test]
fn a_body_that_is_not_whole_yet_can_be_skipped() {
    let mut reader = FrameReader::new();
    let stream = [frame(CALL, &[1; 20]), frame(CALL, &[2])].concat();
    let most = |_: &FromCaller| Some(20);
    let (first, rest) = stream.split_at(HEADER_BYTES - 1);
    assert!(drain(&mut reader, first, most).unwrap().is_empty());
    assert_eq!(
        (reader.unfinished(), reader.skip_unfinished()),
        (None, None)
    );
    let (second, rest) = rest.split_at(5);
    assert!(drain(&mut reader, second, most).unwrap().is_empty());
    assert_eq!((reader.unfinished(), reader.left()), (Some(20), 16));
    assert_eq!(reader.skip_unfinished(), Some(CALL));
    assert_eq!((reader.unfinished(), reader.left()), (None, 16));
    let all = drain(&mut reader, rest, most).unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].ends_with("[2]"), "{}", all[0]);
}

#[test]
fn a_large_body_comes_through_in_pieces() {
    let large: Vec<u8> = (0..300_000_u32).map(|at| at as u8).collect();
    let stream = frame(CALL, &large);
    let mut reader = FrameReader::<FromCaller>::new();
    let mut found = None;
    for part in stream.chunks(7_001) {
        let mut part = part;
        while let Some(arrived) = reader.feed(&mut part, |_| Some(300_000)).unwrap() {
            found = Some(arrived);
        }
    }
    let Some(Arrived::Frame { body, .. }) = found else {
        panic!("one frame");
    };
    assert!(body.bytes() == large);
}

#[test]
fn one_event_goes_to_all_watchers_whatever_the_stream_takes() {
    let event = Arc::new(Body::write("state", 100).unwrap());
    let mut stream = Vec::new();
    for number in [5, 6, 7] {
        let mut frame = Outgoing::event(number, event.clone());
        while !frame.is_done() {
            let [head, body] = frame.parts();
            let some: Vec<u8> = head.iter().chain(body).take(4).copied().collect();
            assert!(!some.is_empty());
            stream.extend(&some);
            frame.advance(some.len());
        }
        assert_eq!(frame.parts(), [&[] as &[u8]; 2]);
    }
    let all = drain(&mut FrameReader::<FromDaemon>::new(), &stream, |_| {
        Some(100)
    })
    .unwrap();
    let expected = [5, 6, 7].map(|number| {
        let header = FromDaemon::Event { number };
        format!("{header:?} {:?}", event.bytes())
    });
    assert_eq!(all, expected);
}

#[test]
fn every_frame_has_its_writer() {
    fn first<H: Header>(frame: &Outgoing) -> impl Debug + PartialEq<String> {
        let [head, body] = frame.parts();
        let (header, length) = H::decode(head.try_into().unwrap()).unwrap();
        assert_eq!(length as usize, body.len());
        format!("{header:?} {length}")
    }
    let body = || Body::write(&1_u8, 1).unwrap();
    let caller = first::<FromCaller>;
    let daemon = first::<FromDaemon>;
    assert_eq!(
        caller(&Outgoing::call(1, 2, body())),
        "Call { number: 1, method: 2 } 1".to_owned()
    );
    assert_eq!(
        caller(&Outgoing::watch(1, 2, body())),
        "Watch { number: 1, stream: 2 } 1".to_owned()
    );
    assert_eq!(
        caller(&Outgoing::stop(1)),
        "Stop { number: 1 } 0".to_owned()
    );
    assert_eq!(
        daemon(&Outgoing::answer(1, body())),
        "Answer { number: 1 } 1".to_owned()
    );
    assert_eq!(
        daemon(&Outgoing::event(1, body())),
        "Event { number: 1 } 1".to_owned()
    );
    assert_eq!(
        daemon(&Outgoing::ended(1, body())),
        "Ended { number: 1 } 1".to_owned()
    );
}
