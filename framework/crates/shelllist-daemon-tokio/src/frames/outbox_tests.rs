//! The order of frames, without a socket.
use futures::FutureExt as _;
use shelllist_daemon_core::socket::{
    Arrived, Event, FrameReader, FromDaemon, Header as _, Never, NotDone,
};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};

use super::{super::places::Places, *};

type Said = Ended<Never>;

fn limits() -> FrameLimits {
    FrameLimits {
        watches: 2,
        unsent_events: 3,
        unsent_event_bytes: 100,
        unsent_ends: 2,
        ..FrameLimits::default()
    }
}

fn outbox() -> Outbox {
    Outbox::new(&limits(), &Shares::new(&limits()))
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
    outbox.answer(1, busy(), Holds::default());
    outbox.stop(1).unwrap();
    let (header, body) = sent(&outbox).unwrap();
    assert_eq!(header, FromDaemon::Ended { number: 1 });
    assert_eq!(body.read::<Said>(), Ok(Ended::Stopped));
    assert!(sent(&outbox).is_none(), "one only");

    outbox.begin(2).unwrap();
    let _over = outbox.open_call(2);
    outbox.answer(2, busy(), Holds::default());
    outbox.stop(2).unwrap();
    assert_eq!(sent(&outbox).unwrap().0, FromDaemon::Answer { number: 2 });
    assert!(sent(&outbox).is_none(), "one only");
}

#[test]
fn what_was_under_way_comes_before_the_end_and_nothing_after_it() {
    let outbox = outbox();
    let _watch = open_watch(&outbox, 1);
    assert!(outbox.state(1, event(b"a"), None));
    outbox.event(1, event(b"b"));
    outbox.stop(1).unwrap();
    outbox.event(1, event(b"c"));
    outbox.lost(1, 1);
    assert!(outbox.state(1, event(b"d"), None));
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
    assert!(outbox.state(1, event(b"first"), None));
    assert!(outbox.state(2, event(b"first"), None));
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
    assert!(outbox.state(1, event(b"whole"), None));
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
    outbox.answer(2, busy(), Holds::default());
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
    let caught_up = outbox
        .answer_and_go_on(1, busy(), Holds::default())
        .unwrap();
    assert!(outbox.state(1, event(b"a"), None));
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
    assert!(
        outbox
            .answer_and_go_on(1, busy(), Holds::default())
            .is_none()
    );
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
    assert!(
        outbox
            .answer_and_go_on(4, busy(), Holds::default())
            .is_none()
    );
    assert_eq!(ended(4), Ended::Refused(Refused::NotDone(NotDone::Busy)));
    outbox.close();
    sent(&outbox).unwrap();
    sent(&outbox).unwrap();
    assert!(
        outbox
            .answer_and_go_on(5, busy(), Holds::default())
            .is_none()
    );
    assert_eq!(ended(5), Ended::Closing);
    drop(calls);
}

/// Two callers of one daemon, with 60 hundred bytes each and 100 together.
fn two_callers() -> [Outbox; 2] {
    let limits = FrameLimits {
        unsent_events: 16,
        unsent_bytes: 6_000,
        unsent_event_bytes: 10_000,
        all_unsent_bytes: 10_000,
        all_watches: 3,
        ..limits()
    };
    let shares = Shares::new(&limits);
    [(), ()].map(|()| Outbox::new(&limits, &shares))
}

/// An event that counts as so many hundred bytes.
fn of_size(hundreds: usize) -> Arc<Body> {
    let size = hundreds * 100 - BESIDE;
    let event = Body::write(&Event::State(&vec![0_u8; size - 3]), 10_000).unwrap();
    assert_eq!(event.length() as usize, size);
    Arc::new(event)
}

fn has_room(outbox: &Outbox, hundreds: usize) -> Option<Unsent> {
    let room = outbox.room_for_state(hundreds * 100 - BESIDE);
    room.now_or_never()
}

#[test]
fn what_waits_for_all_callers_together_is_bounded_and_first_states_count() {
    let [one, other] = two_callers();
    let _watches = [open_watch(&one, 1), open_watch(&other, 1)];
    assert!(one.state(1, of_size(50), None));
    assert!(has_room(&other, 50).is_some());
    assert!(has_room(&other, 51).is_none());
    assert!(!other.state(1, of_size(51), None), "there are 50 left");
    assert!(sent(&other).is_none(), "nothing of it is kept");
    other.event(1, of_size(51));
    assert!(other.is_behind(1), "nor of an event");
    assert_eq!(sent_event(&other), Event::Missed(1));

    // A frame counts until it is written, not only until the writer has it.
    let leaving = one.next().now_or_never().unwrap();
    assert!(!other.state(1, of_size(51), None));
    drop(leaving);
    // Room that was kept counts at once, for a state that is smaller or larger by then.
    let room = has_room(&other, 51).unwrap();
    assert!(has_room(&one, 50).is_none());
    let ones = has_room(&one, 49).unwrap();
    assert!(
        !other.state(1, of_size(52), Some(room)),
        "it grew too large"
    );
    drop(ones);
    let room = has_room(&other, 40);
    assert!(other.state(1, of_size(51), room));
    assert!(has_room(&one, 50).is_none());
    assert!(has_room(&one, 49).is_some());
    assert!(!other.is_behind(1));
}

#[test]
fn one_caller_has_only_its_share() {
    let [one, other] = two_callers();
    let _watches = [open_watch(&one, 1), open_watch(&one, 2)];
    let _other = open_watch(&other, 1);
    assert!(one.state(1, of_size(30), None));
    one.event(1, of_size(20));
    one.event(2, of_size(11));
    assert!(one.is_behind(2) && !one.is_behind(1));
    assert!(other.state(1, of_size(50), None), "the others have theirs");
    // What is thrown away is free at once, and so is all of a caller that has left.
    one.lost(1, 1);
    assert!(has_room(&one, 30).is_none(), "20 are left");
    other.leave();
    assert!(has_room(&one, 30).is_some());
}

#[test]
fn an_end_always_comes_and_keeps_the_place_of_its_watch_until_it_is_written() {
    let [one, other] = two_callers();
    let _watches = [
        open_watch(&one, 1),
        open_watch(&one, 2),
        open_watch(&other, 1),
    ];
    assert!(one.state(1, of_size(60), None), "nothing is left for it");
    let long = Ended::<Vec<u8>>::Refused(Refused::Said(vec![0; 60]));
    one.end(2, Body::write(&long, 1_000).unwrap());
    sent(&one).unwrap();
    let may_begin = |number| {
        [&one, &other].map(|caller| {
            caller.begin(number).unwrap();
            caller.open_watch(number).is_some()
        })
    };
    assert_eq!(may_begin(3), [false, false], "it is not written");
    let leaving = one.next().now_or_never().unwrap().unwrap();
    assert_eq!(may_begin(4), [false, false], "nor is it now");
    drop(leaving);
    assert_eq!(may_begin(5), [true, false], "there is one for both");
    // What the caller has ended itself has no long end.
    one.stop(5).unwrap();
    assert_eq!(may_begin(6), [true, false]);
}

#[test]
fn a_caller_that_has_left_has_nothing_any_more() {
    let [one, other] = two_callers();
    let (over, _) = open_watch(&one, 1);
    let _second = open_watch(&one, 2);
    assert!(one.state(1, of_size(50), None));
    one.end(2, api::ended(&Ended::Finished));
    one.begin(3).unwrap();
    let _call = one.open_call(3);
    one.leave();
    assert!(over.now_or_never().is_some(), "its worker is told");
    // Who still works for a number of it is not heard.
    one.event(1, of_size(20));
    assert!(one.state(1, of_size(20), None));
    one.answer(3, busy(), Holds::default());
    assert!(sent(&one).is_none());
    let state = one.lock();
    assert_eq!((state.watches, state.lasts), (0, 0));
    drop(state);
    for number in [1, 2] {
        open_watch(&other, number);
    }
    assert!(has_room(&other, 60).is_some());
}

#[test]
fn large_answers_have_a_share_of_their_own_and_small_ones_always_room() {
    let limits = FrameLimits {
        all_answer_bytes: 4 * SMALL,
        ..limits()
    };
    let shares = Shares::new(&limits);
    let [one, other, third] = [(), (), ()].map(|()| Outbox::new(&limits, &shares));
    let policy = MethodPolicy::new(ExecutionMode::Read, Sensitivity::Public, "test");
    let places = Places::new(64);
    let place = || Arc::new(places.take(1, &"a".into(), &policy).unwrap());
    let room = |outbox: &Outbox, size: usize| {
        let answer = Body::write(&vec![0_u8; size - 3], u32::MAX).unwrap();
        assert_eq!(answer.length() as usize, size);
        outbox.room_for_answer(&answer, place())
    };
    let first = room(&one, SMALL + 1).unwrap();
    assert!(room(&one, SMALL + 1).is_none(), "one caller has half");
    let second = room(&other, 2 * SMALL).unwrap();
    assert!(room(&third, SMALL + 1).is_none(), "there are four in all");
    assert!(room(&one, SMALL).is_some() && room(&third, SMALL).is_some());
    drop(first);
    assert!(room(&third, SMALL + 1).is_some());
    drop(second);
}

#[test]
fn all_callers_together_have_so_many_watches() {
    let [one, other] = two_callers();
    let _watches = [open_watch(&one, 1), open_watch(&one, 2)];
    let _third = open_watch(&other, 1);
    other.begin(2).unwrap();
    assert!(other.open_watch(2).is_none());
    // Also none that follows an answer.
    other.begin(3).unwrap();
    let _over = other.open_call(3);
    assert!(
        other
            .answer_and_go_on(3, busy(), Holds::default())
            .is_none()
    );
    one.stop(1).unwrap();
    assert!(other.open_watch(4).is_some());
    drop(one);
    drop(other);
}

#[test]
fn what_a_frame_has_beside_its_body_is_counted_in_full() {
    // The queue can have twice the room that it uses.
    let in_queue = 2 * size_of::<Waiting>();
    let around_the_body = size_of::<Body>() + 2 * size_of::<usize>();
    assert!(in_queue + around_the_body <= BESIDE, "{in_queue}");
}
