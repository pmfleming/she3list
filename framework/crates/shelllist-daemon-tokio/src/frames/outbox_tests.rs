//! The order of frames, without a socket.
use futures::FutureExt as _;
use shelllist_daemon_core::socket::{
    Arrived, Event, FrameReader, FromDaemon, Header as _, Never, NotDone,
};

use super::*;

type Said = Ended<Never>;

fn outbox() -> Outbox {
    Outbox::new(&FrameLimits {
        watches: 2,
        unsent_events: 3,
        unsent_event_bytes: 100,
        unsent_ends: 2,
        ..FrameLimits::default()
    })
}

fn busy() -> Body {
    api::refusal(&Refused::NotDone(NotDone::Busy))
}

fn event(content: &[u8]) -> Arc<Body> {
    Arc::new(Body::write(&Event::State(content), 1_000).unwrap())
}

/// The next frame, if there is one.
fn sent(outbox: &Outbox) -> Option<(FromDaemon, Body)> {
    let leaving = outbox.next().now_or_never()??;
    let bytes = leaving.frame.parts().concat();
    match FrameReader::new().feed(&mut bytes.as_slice(), |_| Some(u32::MAX)) {
        Ok(Some(Arrived::Frame { header, body })) => Some((header, body)),
        other => panic!("{other:?}"),
    }
}

fn sent_event(outbox: &Outbox) -> Event<Vec<u8>> {
    match sent(outbox) {
        Some((FromDaemon::Event { .. }, body)) => body.read().unwrap(),
        other => panic!("{other:?}"),
    }
}

fn open_watch(outbox: &Outbox, number: u64) -> (Over, Arc<Notify>) {
    outbox.begin(number).unwrap();
    outbox.open_watch(number).unwrap()
}

#[test]
fn numbers_only_go_up() {
    let outbox = outbox();
    assert_eq!(outbox.stop(0), Err(Misused::Stop));
    outbox.begin(0).unwrap();
    outbox.begin(5).unwrap();
    assert_eq!(outbox.begin(5), Err(Misused::Number));
    assert_eq!(outbox.begin(4), Err(Misused::Number), "it was never used");
    assert_eq!(outbox.stop(6), Err(Misused::Stop));
    outbox.begin(u64::MAX).unwrap();
}

#[test]
fn a_number_has_one_last_frame_whoever_comes_first() {
    let outbox = outbox();
    outbox.begin(1).unwrap();
    let mut over = outbox.open_call(1);
    assert!(
        over.try_recv()
            .is_err_and(|it| it == oneshot::error::TryRecvError::Empty)
    );
    outbox.stop(1).unwrap();
    assert!(over.now_or_never().is_some(), "its worker is told");
    outbox.answer(1, busy(), None);
    outbox.stop(1).unwrap();
    let (header, body) = sent(&outbox).unwrap();
    assert_eq!(header, FromDaemon::Ended { number: 1 });
    assert_eq!(body.read::<Said>(), Ok(Ended::Stopped));
    assert!(sent(&outbox).is_none(), "one only");

    outbox.begin(2).unwrap();
    let _over = outbox.open_call(2);
    outbox.answer(2, busy(), None);
    outbox.stop(2).unwrap();
    assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Answer { number: 2 });
    assert!(sent(&outbox).is_none(), "one only");
}

#[test]
fn what_was_under_way_comes_before_the_end_and_nothing_after_it() {
    let outbox = outbox();
    let _watch = open_watch(&outbox, 1);
    outbox.state(1, event(b"a"));
    outbox.event(1, event(b"b"));
    outbox.stop(1).unwrap();
    outbox.event(1, event(b"c"));
    outbox.lost(1, 1);
    outbox.state(1, event(b"d"));
    outbox.end(1, api::ended(&Ended::Finished));
    assert_eq!(sent_event(&outbox), Event::State(b"a".to_vec()));
    assert_eq!(sent_event(&outbox), Event::State(b"b".to_vec()));
    let (_, body) = sent(&outbox).unwrap();
    assert_eq!(body.read::<Said>(), Ok(Ended::Stopped));
    assert!(sent(&outbox).is_none());
}

#[test]
fn a_reader_that_is_too_slow_misses_what_waits_and_nothing_else() {
    let outbox = outbox();
    let (_over, caught_up) = open_watch(&outbox, 1);
    let _other = open_watch(&outbox, 2);
    outbox.state(1, event(b"first"));
    outbox.state(2, event(b"first"));
    for _ in 0..3 {
        outbox.event(1, event(b"x"));
    }
    outbox.event(2, event(b"kept"));
    assert!(!outbox.is_behind(1));
    outbox.event(1, event(b"one too many"));
    assert!(outbox.is_behind(1) && !outbox.is_behind(2));
    // Until it has read on, they are only counted.
    outbox.event(1, event(b"x"));
    outbox.lost(1, 10);
    assert_eq!(outbox.lock().queue.len(), 4, "nothing more is kept");

    // What a watch begins with is never thrown away.
    assert_eq!(sent_event(&outbox), Event::State(b"first".to_vec()));
    assert_eq!(sent_event(&outbox), Event::State(b"first".to_vec()));
    assert_eq!(sent_event(&outbox), Event::State(b"kept".to_vec()));
    assert!(caught_up.notified().now_or_never().is_none());
    assert_eq!(sent_event(&outbox), Event::Missed(3 + 1 + 1 + 10));
    assert!(caught_up.notified().now_or_never().is_some());
    assert!(outbox.is_behind(1), "until it has the whole state");
    outbox.state(1, event(b"whole"));
    outbox.event(1, event(b"after"));
    assert_eq!(sent_event(&outbox), Event::State(b"whole".to_vec()));
    assert_eq!(sent_event(&outbox), Event::State(b"after".to_vec()));
}

#[test]
fn large_events_fill_the_room_earlier_and_one_always_has_some() {
    let outbox = outbox();
    let _watch = open_watch(&outbox, 1);
    outbox.event(1, event(&[0; 500]));
    assert!(!outbox.is_behind(1));
    outbox.event(1, event(b"small"));
    assert!(outbox.is_behind(1));
    assert_eq!(sent_event(&outbox), Event::Missed(2));
}

#[test]
fn a_gap_of_a_watch_that_has_ended_is_not_told() {
    let outbox = outbox();
    let _watch = open_watch(&outbox, 1);
    outbox.lost(1, 1);
    outbox.stop(1).unwrap();
    assert_eq!(sent(&outbox).unwrap().0.number(), 1);
    assert!(sent(&outbox).is_none());
}

#[test]
fn there_are_so_many_watches_and_an_ended_one_makes_room() {
    let outbox = outbox();
    let _first = open_watch(&outbox, 1);
    let _second = open_watch(&outbox, 2);
    assert!(outbox.open_watch(3).is_none());
    outbox.stop(1).unwrap();
    assert!(outbox.open_watch(3).is_some());
}

#[test]
fn a_caller_that_does_not_read_its_ends_is_not_heard() {
    let outbox = outbox();
    outbox.turn_away_call(1, NotDone::Busy);
    assert!(outbox.room().now_or_never().is_some());
    outbox.turn_away_watch(2, NotDone::Busy);
    assert!(outbox.room().now_or_never().is_none());
    sent(&outbox).unwrap();
    assert!(outbox.room().now_or_never().is_some());
}

#[test]
fn going_away_ends_watches_at_once_and_waits_for_answers() {
    let outbox = outbox();
    let (over, _) = open_watch(&outbox, 1);
    outbox.begin(2).unwrap();
    let _over = outbox.open_call(2);
    outbox.close();
    assert!(over.now_or_never().is_some());
    let (_, body) = sent(&outbox).unwrap();
    assert_eq!(body.read::<Said>(), Ok(Ended::Closing));
    outbox.turn_away_watch(3, NotDone::Stopping);
    let (_, body) = sent(&outbox).unwrap();
    assert_eq!(body.read::<Said>(), Ok(Ended::Closing));
    assert!(outbox.next().now_or_never().is_none(), "one is open");
    outbox.answer(2, busy(), None);
    assert!(sent(&outbox).is_some());
    assert!(
        outbox.next().now_or_never().unwrap().is_none(),
        "all is said"
    );
}

#[test]
fn a_result_whose_work_goes_on_makes_its_number_a_watch() {
    let outbox = outbox();
    outbox.begin(1).unwrap();
    let over = outbox.open_call(1);
    let caught_up = outbox.answer_and_go_on(1, busy(), None).unwrap();
    outbox.state(1, event(b"a"));
    for _ in 0..4 {
        outbox.event(1, event(b"x"));
    }
    assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Answer { number: 1 });
    assert_eq!(sent_event(&outbox), Event::State(b"a".to_vec()));
    assert_eq!(sent_event(&outbox), Event::Missed(4));
    assert!(caught_up.notified().now_or_never().is_some());
    outbox.stop(1).unwrap();
    assert!(over.now_or_never().is_some(), "its worker is told");
    assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Ended { number: 1 });
    assert!(sent(&outbox).is_none());
    assert_eq!(outbox.lock().watches, 0);
}

#[test]
fn what_cannot_go_on_as_a_watch_still_has_its_answer_and_an_end() {
    let outbox = outbox();
    outbox.begin(1).unwrap();
    let _over = outbox.open_call(1);
    outbox.stop(1).unwrap();
    assert!(outbox.answer_and_go_on(1, busy(), None).is_none());
    assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Ended { number: 1 });
    assert!(sent(&outbox).is_none(), "it was stopped before its answer");

    let _watches = [open_watch(&outbox, 2), open_watch(&outbox, 3)];
    let calls = [4, 5].map(|number| {
        outbox.begin(number).unwrap();
        outbox.open_call(number)
    });
    let ended = |number| {
        assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Answer { number });
        let (header, body) = sent(&outbox).unwrap();
        assert_eq!(header, FromDaemon::Ended { number });
        body.read::<Said>().unwrap()
    };
    assert!(outbox.answer_and_go_on(4, busy(), None).is_none());
    assert_eq!(ended(4), Ended::Refused(Refused::NotDone(NotDone::Busy)));
    outbox.close();
    sent(&outbox).unwrap();
    sent(&outbox).unwrap();
    assert!(outbox.answer_and_go_on(5, busy(), None).is_none());
    assert_eq!(ended(5), Ended::Closing);
    drop(calls);
}
