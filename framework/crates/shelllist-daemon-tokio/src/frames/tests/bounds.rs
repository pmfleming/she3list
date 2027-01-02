//! What all callers together may have, and when it is free again.
use super::*;

/// Many times what a socket holds.
const ALL: usize = 2 * 1024 * 1024;
const BUSY: Ended<NotWatched> = Ended::Refused(Refused::NotDone(NotDone::Busy));

/// One caller can have all there is. Nobody is cut off within the time of a test.
fn limits() -> FrameLimits {
    FrameLimits {
        unsent_event_bytes: 2 * ALL,
        unsent_bytes: ALL,
        all_unsent_bytes: ALL,
        write: LONG,
        ..FrameLimits::default()
    }
}

/// Lets the watches of `peer` begin, and an effect that goes on without it.
async fn with_work(door: &Door, peer: &mut Peer) {
    peer.watch(1, &Part::Numbers).await;
    peer.count(1).await;
    peer.work(2, Work::Finish).await;
    door.service.begun(1).await;
}

/// It waits to be written for so many callers.
async fn waits_for(event: &Arc<Body>, callers: usize) {
    until(|| Arc::strong_count(event) == 1 + callers).await;
}

/// A caller that does not read and has all that may be unsent but for `left` bytes or a few
/// less. A state or an event counts with 256 bytes more than it has.
async fn stuck(door: &Door, left: usize) -> Peer {
    let mut stuck = door.caller().await;
    stuck.watch(1, &Part::Numbers).await;
    stuck.count(1).await;
    // One that is being written, and one behind it.
    let halves = [0, left].map(|less| door.service.count(ALL / 2 - 256 - less));
    let all: usize = halves.iter().map(|it| it.length() as usize).sum();
    assert!((ALL - 512 - left..ALL - 512).contains(&all));
    waits_for(&halves[1], 1).await;
    stuck
}

#[tokio::test]
async fn the_watches_of_a_caller_that_has_left_are_free_while_its_work_goes_on() {
    let limits = FrameLimits {
        all_watches: 1,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let (mut first, mut second) = (door.caller().await, door.caller().await);
    with_work(&door, &mut first).await;
    drop(first);
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
    second.watch(1, &Part::Numbers).await;
    second.count(1).await;
    assert_eq!(door.service.ended.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn what_waits_for_a_caller_that_has_left_is_free_while_its_work_goes_on() {
    let door = Door::open(Service::new(), limits()).await;
    let mut first = door.caller().await;
    with_work(&door, &mut first).await;
    // One that is being written, and one behind it.
    let events = [1, 2].map(|part| door.service.count(part * ALL / 4));
    waits_for(&events[1], 1).await;
    drop(first);
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
    for event in &events {
        waits_for(event, 0).await;
    }
    let mut second = door.caller().await;
    second.watch(1, &Part::Numbers).await;
    assert_eq!(second.count(1).await, 2);
    door.service.count(3 * ALL / 4);
    assert_eq!(second.count(1).await, 3, "the event itself");
    assert_eq!(door.service.ended.load(Ordering::SeqCst), 0);
}

/// The same when the task of the connection is dropped and not ended.
#[tokio::test]
async fn what_waits_on_a_connection_that_was_dropped_is_free_while_its_work_goes_on() {
    let door = Door::open(Service::new(), limits()).await;
    let mut peer = door.caller().await;
    with_work(&door, &mut peer).await;
    let events = [1, 2].map(|part| door.service.count(part * ALL / 4));
    waits_for(&events[1], 1).await;
    door.serving.abort();
    for event in &events {
        waits_for(event, 0).await;
    }
    assert_eq!(door.service.ended.load(Ordering::SeqCst), 0);
}

/// Its states are as large as its events, so there is no room for either.
#[tokio::test]
async fn a_caller_that_reads_gets_the_state_when_who_has_the_room_is_cut_off() {
    let limits = FrameLimits {
        write: Duration::from_secs(1),
        ..limits()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut quick = door.caller().await;
    quick.watch(1, &Part::Newest).await;
    quick.count(1).await;
    let _stuck = stuck(&door, 100).await;
    door.service.newest.send_replace((7, vec![0; 200]));
    assert_eq!(quick.event(1).await, Event::Missed(1));
    quick.count(1).await;
    door.service.newest.send_replace((90, vec![0; 200]));
    assert_eq!(quick.count(1).await, 90, "the event itself");
}

/// Whoever tells the changes may wait until they are taken. That must not wait for one caller.
#[tokio::test]
async fn nothing_listens_for_changes_while_a_state_waits_for_room() {
    let door = Door::open(Service::new(), limits()).await;
    let mut quick = door.caller().await;
    quick.watch(1, &Part::Newest).await;
    quick.count(1).await;
    assert_eq!(door.service.newest.receiver_count(), 1);
    let stuck = stuck(&door, 100).await;
    door.service.newest.send_replace((7, vec![0; 200]));
    assert_eq!(quick.event(1).await, Event::Missed(1));
    until(|| door.service.newest.receiver_count() == 0).await;
    drop(stuck);
    quick.count(1).await;
    assert_eq!(door.service.newest.receiver_count(), 1);
}

/// The time for it is one, however often the service is asked.
#[tokio::test]
async fn a_watch_that_begins_has_its_time_once() {
    let service = Service {
        slow: Duration::from_millis(1_500),
        ..Service::new()
    };
    let limits = FrameLimits {
        state: Duration::from_secs(2),
        ..limits()
    };
    let door = Door::open(service, limits).await;
    let (mut peer, _stuck) = (door.caller().await, stuck(&door, 100).await);
    door.service.newest.send_replace((7, vec![0; 200]));
    let begun = Instant::now();
    peer.watch(1, &Part::Newest).await;
    assert_eq!(peer.ended(1).await, BUSY);
    let took = begun.elapsed();
    assert!((2_000..3_200).contains(&took.as_millis()), "{took:?}");
}

/// Each asks once to hear how large the state is, and once more when it has room for it.
#[tokio::test]
async fn many_who_wait_for_room_do_not_all_ask_for_the_state_whenever_some_is_free() {
    const WAITING: u64 = 12;
    let door = Door::open(Service::new(), limits()).await;
    let mut peers = Vec::new();
    for _ in 0..WAITING {
        peers.push(door.caller().await);
    }
    // There is room for one state of `Wide` at a time.
    let _stuck = stuck(&door, 700).await;
    let before = door.service.watched.load(Ordering::SeqCst);
    for peer in &mut peers {
        peer.watch(1, &Part::Wide).await;
    }
    for peer in &mut peers {
        peer.event(1).await;
    }
    let asked = door.service.watched.load(Ordering::SeqCst) - before;
    assert!(asked <= 2 * WAITING as usize, "asked {asked} times");
}

/// The time in which there is nothing for it counts against the time in which it made the
/// daemon wait. Both are longer than the limit in all.
#[tokio::test]
async fn a_caller_that_catches_up_again_and_again_is_not_cut_off() {
    let limits = FrameLimits {
        write: LONG,
        behind: Duration::from_secs(3),
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    peer.count(1).await;
    for count in 1..=3 {
        // More than a socket holds, and little to read.
        door.service.count(ALL / 4);
        sleep(Duration::from_millis(1_100)).await;
        assert_eq!(peer.count(1).await, count);
        sleep(Duration::from_millis(1_200)).await;
    }
    peer.is_heard(2).await;
}

#[tokio::test]
async fn the_journal_is_told_once_each_time_all_is_used_up() {
    let (logs, _capture) = Logs::start();
    let limits = FrameLimits {
        all_watches: 4,
        ..limits()
    };
    let door = Door::open(Service::new(), limits).await;
    let told = |what: &str| logs.matching(&["WARN", "used up", what]).len();
    let mut peer = door.caller().await;
    for round in 0..2 {
        let first = 10 * round;
        for number in first + 1..=first + 4 {
            peer.watch(number, &Part::Numbers).await;
            peer.count(number).await;
        }
        assert_eq!(
            told("watches"),
            round as usize,
            "all are there, and none is refused"
        );
        for number in first + 5..=first + 7 {
            peer.watch(number, &Part::Numbers).await;
            assert_eq!(peer.ended(number).await, BUSY);
        }
        assert_eq!(told("watches"), 1 + round as usize);
        for number in first + 1..=first + 4 {
            peer.send(Outgoing::stop(number)).await;
            assert_eq!(peer.ended(number).await, Ended::Stopped);
        }
    }
    let stuck = stuck(&door, 400).await;
    assert_eq!(told("unsent"), 0);
    peer.watch(30, &Part::Newest).await;
    peer.count(30).await;
    door.service.newest.send_replace((7, vec![0; 200]));
    assert_eq!(peer.event(30).await, Event::Missed(1));
    for number in 31..=32 {
        peer.watch(number, &Part::Wide).await;
    }
    sleep(SOON).await;
    assert_eq!(told("unsent"), 1);
    drop(stuck);
    assert!(matches!(
        peer.next().await,
        Some((FromDaemon::Event { .. }, _))
    ));
}

/// More than a small request.
fn long(number: u64, begins: &str) -> Outgoing {
    unlock(number, &format!("{begins}{}", "x".repeat(150_000)))
}

fn for_long_requests() -> (Service, FrameLimits) {
    let service = Service {
        request_bytes: 200_000,
        ..Service::new()
    };
    // For one of them, and not for two.
    let limits = FrameLimits {
        all_request_bytes: 250_000,
        ..FrameLimits::default()
    };
    (service, limits)
}

#[tokio::test]
async fn long_requests_have_a_share_until_their_work_has_ended_and_small_ones_always_room() {
    let (logs, _capture) = Logs::start();
    let (service, limits) = for_long_requests();
    let door = Door::open(service, limits).await;
    let (mut first, mut second) = (door.caller().await, door.caller().await);
    let wrong = Err(Refused::Said(NotUnlocked::Wrong));
    let sent = bytes(&long(1, "no"));
    let (most, last) = sent.split_at(sent.len() - 1);
    first.stream.write_all(most).await.unwrap();
    sleep(SOON).await;
    // It is not whole yet and has the room.
    for number in [1, 2] {
        second.send(long(number, "no")).await;
        let busy = Refused::NotDone(NotDone::Busy);
        assert_eq!(second.refused(number).await, busy);
    }
    second.is_heard(3).await;
    assert_eq!(logs.matching(&["WARN", "used up", "requests"]).len(), 1);
    first.stream.write_all(last).await.unwrap();
    assert_eq!(first.answer::<(), _>(1).await, wrong);
    second.send(long(4, "no")).await;
    assert_eq!(second.answer::<(), _>(4).await, wrong);

    first.send(long(2, "slow")).await;
    door.service.begun(1).await;
    // Its caller is gone, and what was asked is still there.
    drop(first);
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
    second.send(long(5, "no")).await;
    assert_eq!(second.refused(5).await, Refused::NotDone(NotDone::Busy));
    door.service.go.notify_one();
    until(|| door.service.gone.lock().unwrap().len() == 2).await;
    sleep(SOON).await;
    second.send(long(6, "no")).await;
    assert_eq!(second.answer::<(), _>(6).await, wrong);
}

#[tokio::test]
async fn a_request_that_comes_drop_by_drop_closes_the_connection_and_makes_room() {
    let (logs, _capture) = Logs::start();
    let (service, limits) = for_long_requests();
    let limits = FrameLimits {
        request: Duration::from_secs(1),
        ..limits
    };
    let door = Door::open(service, limits).await;
    let mut peer = door.caller().await;
    // The time is for each, and who sends nothing has no time.
    sleep(Duration::from_millis(1_200)).await;
    for number in 1..=3 {
        let sent = bytes(&long(number, "no"));
        let (most, last) = sent.split_at(100_000);
        peer.stream.write_all(most).await.unwrap();
        sleep(Duration::from_millis(400)).await;
        peer.stream.write_all(last).await.unwrap();
        assert!(peer.answer::<(), NotUnlocked>(number).await.is_err());
    }
    let begun = Instant::now();
    let sent = bytes(&long(4, "no"));
    for byte in &sent {
        if peer.stream.write_all(&[*byte]).await.is_err() {
            break;
        }
        sleep(Duration::from_millis(10)).await;
        assert!(begun.elapsed() < LONG, "it was never cut off");
    }
    assert_eq!(logs.matching(&["WARN", "not whole in time"]).len(), 1);
    let mut other = door.caller().await;
    other.send(long(1, "no")).await;
    assert!(other.answer::<(), NotUnlocked>(1).await.is_err());
}

#[tokio::test]
async fn answers_that_nobody_reads_have_a_share_and_one_over_it_is_lost() {
    let (logs, _capture) = Logs::start();
    let service = Service {
        answer_bytes: Some(1_000_000),
        ..Service::new()
    };
    let limits = FrameLimits {
        all_answer_bytes: 4_100_000,
        write: LONG,
        ..FrameLimits::default()
    };
    let door = Door::open(service, limits).await;
    let mut peers = [
        door.caller().await,
        door.caller().await,
        door.caller().await,
    ];
    let mut done = 0;
    // The first asks for one more than its half.
    for (peer, count) in [(0, 3), (1, 2), (2, 1)] {
        for number in 1..=count {
            done += 1;
            peers[peer].work(number, Work::Finish).await;
            door.service.begun(done).await;
            door.service.go.notify_one();
            door.service.ended(done).await;
        }
    }
    let [mut first, second, mut third] = peers;
    let lost = Refused::Unknown(Unknown::Unwritable);
    assert_eq!(third.refused(1).await, lost, "there is no room in all");
    third.is_heard(2).await;
    let whole = Ok(vec![7; 1_000_000]);
    for number in 1..=2 {
        assert_eq!(first.answer::<Vec<u8>, Never>(number).await, whole);
    }
    assert_eq!(first.refused(3).await, lost, "it had its half");
    assert_eq!(logs.matching(&["WARN", "no room for an answer"]).len(), 2);
    drop(second);
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
    third.work(3, Work::Finish).await;
    door.service.begun(done + 1).await;
    door.service.go.notify_one();
    assert_eq!(third.answer::<Vec<u8>, Never>(3).await, whole);
}

#[test]
fn what_a_daemon_declares_is_at_most_half_of_what_there_is_for_it() {
    const MIB: u32 = 1024 * 1024;
    let limits = FrameLimits::default();
    let most = Largest {
        request: 96 * MIB,
        answer: 96 * MIB,
        state: 64 * MIB,
        part: 64 * 1024,
    };
    limits.have_room_for(most).unwrap();
    for (sort, more) in [
        (
            "request",
            Largest {
                request: 96 * MIB + 1,
                ..most
            },
        ),
        (
            "answer",
            Largest {
                answer: 96 * MIB + 1,
                ..most
            },
        ),
        (
            "part",
            Largest {
                part: 64 * 1024 + 1,
                ..most
            },
        ),
        (
            "state",
            Largest {
                state: 64 * MIB + 1,
                ..most
            },
        ),
    ] {
        let said = limits.have_room_for(more).unwrap_err().to_string();
        assert!(said.contains(&format!("declares a {sort} of ")), "{said}");
    }
}

/// However many come at once: each leads to an answer that waits.
#[tokio::test]
async fn no_more_is_read_than_there_may_be_answers_that_wait() {
    let (logs, _capture) = Logs::start();
    let limits = FrameLimits {
        unsent_ends: 4,
        ..limits()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut stuck = stuck(&door, 100).await;
    let many: Vec<u8> = (10..110)
        .flat_map(|number| bytes(&Outgoing::watch(number, 99, body(&()))))
        .collect();
    stuck.stream.write_all(&many).await.unwrap();
    let turned_away = || logs.matching(&["a request was turned away"]).len();
    until(|| turned_away() == 4).await;
    sleep(SOON).await;
    assert_eq!(turned_away(), 4);
    // It reads again, and hears of each.
    let mut heard = 0;
    while heard < 100 {
        let (header, _) = stuck.next().await.unwrap();
        heard += u32::from(matches!(header, FromDaemon::Ended { .. }));
    }
}
