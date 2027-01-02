//! The whole state, and then what changes.
use super::*;

#[tokio::test]
async fn a_watch_begins_with_the_whole_state_and_ends_once() {
    let door = Door::usual().await;
    door.service.count(0);
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    assert_eq!(peer.count(1).await, 1);
    door.service.count(0);
    door.service.count(0);
    assert_eq!(peer.count(1).await, 2);
    assert_eq!(peer.count(1).await, 3);
    peer.send(Outgoing::stop(1)).await;
    assert_eq!(peer.ended(1).await, Ended::Stopped);
    door.service.watchers(0).await;
    door.service.count(0);
    peer.send(Outgoing::stop(1)).await;
    peer.is_heard(2).await;

    // One that comes to its own end.
    peer.watch(3, &Part::Done).await;
    assert_eq!(peer.count(3).await, 4);
    assert_eq!(peer.count(3).await, 99);
    assert_eq!(peer.ended(3).await, Ended::Finished);
    // And those that never begin.
    peer.watch(4, &Part::Refuse).await;
    let said = Refused::Said(NotWatched::NoSuchPart);
    assert_eq!(peer.ended(4).await, Ended::Refused(said));
    peer.send(Outgoing::watch(5, COUNT, body(&200_u8))).await;
    let unreadable = Refused::NotDone(NotDone::Unreadable);
    assert_eq!(peer.ended(5).await, Ended::Refused(unreadable));
    peer.is_heard(6).await;
}

#[tokio::test]
async fn the_value_of_a_channel_is_a_state_and_so_is_each_later_one() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    door.service.newest.send_replace((5, vec![]));
    peer.watch(1, &Part::Newest).await;
    assert_eq!(peer.count(1).await, 6);
    // What is in the first state does not come once more.
    door.service.newest.send_replace((7, vec![]));
    assert_eq!(peer.count(1).await, 7);
    peer.send(Outgoing::stop(1)).await;
    assert_eq!(peer.ended(1).await, Ended::Stopped);
    // The channel can count who watches.
    until(|| door.service.newest.receiver_count() == 0).await;
}

#[tokio::test]
async fn a_state_that_is_too_large_ends_the_watch_and_says_so() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    let too_large = || Ended::Refused(Refused::Unknown(Unknown::TooLarge));
    peer.watch(1, &Part::Large).await;
    assert_eq!(peer.ended(1).await, too_large());
    peer.watch(2, &Part::Grows).await;
    assert_eq!(peer.count(2).await, 0);
    assert_eq!(peer.ended(2).await, too_large());
    peer.is_heard(3).await;
}

#[tokio::test]
async fn a_service_that_panics_ends_the_watch_with_a_ticket() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Panic("oh".into())).await;
    let Ended::Refused(Refused::Failed { ticket }) = peer.ended(1).await else {
        panic!("another end");
    };
    let ticket = format!("ticket={ticket}");
    assert_eq!(logs.matching(&["ERROR", &ticket, "count"]).len(), 1);
    peer.is_heard(2).await;
}

#[tokio::test]
async fn a_state_that_does_not_come_ends_the_watch() {
    let limits = FrameLimits {
        state: SOON,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Silent).await;
    let late = Refused::Unknown(Unknown::Late);
    assert_eq!(peer.ended(1).await, Ended::Refused(late));
}

#[tokio::test]
async fn two_watchers_get_the_same_bytes_and_they_are_written_once() {
    let door = Door::usual().await;
    let mut peers = [door.caller().await, door.caller().await];
    for (peer, number) in peers.iter_mut().zip([7, 8]) {
        peer.watch(number, &Part::Numbers).await;
        peer.count(number).await;
    }
    let event = door.service.count(40);
    let shared = Arc::downgrade(&event);
    for (peer, number) in peers.iter_mut().zip([7, 8]) {
        let (header, body) = peer.next().await.unwrap();
        assert_eq!(header, FromDaemon::Event { number });
        assert_eq!(body.bytes(), event.bytes());
    }
    // Nobody has made a copy of his own that lives on.
    drop(event);
    until(|| shared.strong_count() == 0).await;
}

/// Encoded once also where it waits: the unsent frames of all watchers share one body.
#[tokio::test]
async fn unsent_events_share_their_body() {
    let door = Door::usual().await;
    let mut peers = Vec::new();
    for _ in 0..3 {
        let mut peer = door.caller().await;
        peer.watch(1, &Part::Numbers).await;
        peer.count(1).await;
        // More than a socket holds, so that it waits.
        peers.push(peer);
    }
    let event = door.service.count(8 * 1024 * 1024);
    until(|| Arc::strong_count(&event) == 1 + 3).await;
    sleep(SOON).await;
    assert_eq!(
        Arc::strong_count(&event),
        1 + 3,
        "one for each, and no copy"
    );
}

#[tokio::test]
async fn a_watcher_that_does_not_read_misses_events_and_gets_the_whole_state() {
    let limits = FrameLimits {
        write: LONG,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut slow = door.caller().await;
    let mut quick = door.caller().await;
    slow.watch(1, &Part::Numbers).await;
    assert_eq!(slow.count(1).await, 0);
    quick.watch(1, &Part::Numbers).await;
    assert_eq!(quick.count(1).await, 0);
    let begun = door.service.watched.load(Ordering::SeqCst);

    const EVENTS: u64 = 200;
    for count in 1..=EVENTS {
        door.service.count(20_000);
        assert_eq!(quick.count(1).await, count, "the other one goes on");
    }
    // It did not read, so nobody has made a state for it yet.
    sleep(SOON).await;
    assert_eq!(door.service.watched.load(Ordering::SeqCst), begun);

    let mut last = 0;
    let missed = loop {
        match slow.event(1).await {
            Event::State((count, _)) => {
                assert_eq!(count, last + 1, "a hole that was not told");
                last = count;
            }
            Event::Missed(missed) => break missed,
        }
    };
    assert_eq!(last + missed, EVENTS, "every event is counted");
    assert!(missed >= 16);
    let Event::State((whole, content)) = slow.event(1).await else {
        panic!("not the state");
    };
    assert_eq!((whole, content), (EVENTS, vec![]), "the whole state");
    door.service.count(0);
    assert_eq!(slow.count(1).await, EVENTS + 1, "and it goes on");
    assert_eq!(door.service.watched.load(Ordering::SeqCst), begun + 1);
}

/// What a channel of the service has lost is the same to the reader.
#[tokio::test]
async fn events_that_the_service_has_lost_are_missed_ones() {
    let service = Service {
        numbers: broadcast::channel(4).0,
        ..Service::new()
    };
    let door = Door::open(service, FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    assert_eq!(peer.count(1).await, 0);
    // On one thread: the watcher does not run in between.
    for _ in 0..10 {
        door.service.count(0);
    }
    assert!(matches!(peer.event(1).await, Event::Missed(6..=10)));
    assert_eq!(peer.count(1).await, 10);
}

#[tokio::test]
async fn a_reader_that_takes_no_frame_in_time_is_cut_off() {
    let limits = FrameLimits {
        write: SOON,
        ..FrameLimits::default()
    };
    let (logs, _capture) = Logs::start();
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    assert_eq!(peer.count(1).await, 0);
    // Somebody who has nothing to read is never too slow.
    sleep(2 * SOON).await;
    peer.is_heard(2).await;
    door.service.count(8 * 1024 * 1024);
    until(|| {
        !logs
            .matching(&["WARN", "did not take a frame in time"])
            .is_empty()
    })
    .await;
    door.service.watchers(0).await;
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
}

#[tokio::test]
async fn there_are_so_many_watches_on_a_connection() {
    let limits = FrameLimits {
        watches: 1,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    peer.count(1).await;
    peer.watch(2, &Part::Numbers).await;
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(peer.ended(2).await, Ended::Refused(busy));
    peer.send(Outgoing::stop(1)).await;
    assert_eq!(peer.ended(1).await, Ended::Stopped);
    peer.watch(3, &Part::Numbers).await;
    peer.count(3).await;
}

#[tokio::test]
async fn there_are_so_many_watches_on_all_connections() {
    let limits = FrameLimits {
        all_watches: 2,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut peers = [door.caller().await, door.caller().await];
    for peer in &mut peers {
        peer.watch(1, &Part::Numbers).await;
        peer.count(1).await;
    }
    let [first, mut second] = peers;
    second.watch(2, &Part::Numbers).await;
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(second.ended(2).await, Ended::Refused(busy));
    // One that has left makes room.
    drop(first);
    door.service.watchers(1).await;
    until_taken(&mut second, 3).await;
}

/// Watches until the daemon takes it. Its place is free only a moment after its caller has left.
async fn until_taken(peer: &mut Peer, first: u64) {
    for number in first.. {
        peer.watch(number, &Part::Numbers).await;
        if matches!(peer.next().await.unwrap().0, FromDaemon::Event { .. }) {
            return;
        }
        sleep(Duration::from_millis(5)).await;
    }
}

/// A door behind which one caller does not read, and has nearly all that may be unsent: there is
/// room for a small state, and none for one of 200 bytes.
async fn nearly_full(state: Duration) -> (Door, Peer) {
    const ALL: usize = 4 * 1024 * 1024;
    let limits = FrameLimits {
        unsent_event_bytes: 2 * ALL,
        unsent_bytes: ALL,
        all_unsent_bytes: ALL,
        write: LONG,
        state,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut stuck = door.caller().await;
    stuck.watch(1, &Part::Numbers).await;
    stuck.count(1).await;
    let event = door.service.count(ALL - 256 - 400);
    assert!((ALL - 256 - 400..ALL - 256 - 300).contains(&(event.length() as usize)));
    sleep(SOON).await;
    assert_eq!(Arc::strong_count(&event), 2, "it waits");
    (door, stuck)
}

#[tokio::test]
async fn a_caller_that_reads_goes_on_while_another_has_all_the_room() {
    let (door, stuck) = nearly_full(LONG).await;
    let mut quick = door.caller().await;
    quick.watch(1, &Part::Numbers).await;
    assert_eq!(quick.count(1).await, 1, "a small state has room");
    for number in 2..5 {
        door.service.count(200);
        assert_eq!(quick.event(1).await, Event::Missed(1));
        assert_eq!(quick.count(1).await, number, "the whole state");
    }
    drop(stuck);
    door.service.watchers(1).await;
    sleep(SOON).await;
    door.service.count(200);
    assert_eq!(quick.count(1).await, 5, "the event itself");
}

#[tokio::test]
async fn a_first_state_waits_for_room_and_is_refused_when_none_comes() {
    let (door, stuck) = nearly_full(Duration::from_secs(1)).await;
    let mut peer = door.caller().await;
    door.service.newest.send_replace((5, vec![0; 200]));
    let begun = Instant::now();
    peer.watch(1, &Part::Newest).await;
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(peer.ended(1).await, Ended::Refused(busy));
    assert!(begun.elapsed() >= Duration::from_secs(1));
    let watched = door.service.watched.load(Ordering::SeqCst);
    peer.watch(2, &Part::Newest).await;
    sleep(SOON).await;
    // It was asked for once, is not kept, and is made anew when there is room.
    assert_eq!(door.service.watched.load(Ordering::SeqCst), watched + 1);
    assert_eq!(door.service.newest.receiver_count(), 0);
    drop(stuck);
    assert_eq!(peer.count(2).await, 8);
    assert_eq!(door.service.watched.load(Ordering::SeqCst), watched + 2);
}

/// Each frame is taken in time, so the time for one frame never ends this.
#[tokio::test]
async fn a_reader_that_never_catches_up_is_cut_off_and_a_quick_one_is_not() {
    let limits = FrameLimits {
        write: LONG,
        behind: Duration::from_millis(1_500),
        ..FrameLimits::default()
    };
    let (logs, _capture) = Logs::start();
    let door = Door::open(Service::new(), limits).await;
    let (mut slow, mut quick) = (door.caller().await, door.caller().await);
    for number in 1..=4 {
        slow.watch(number, &Part::Numbers).await;
    }
    quick.watch(1, &Part::Numbers).await;
    let service = door.service.clone();
    let telling = tokio::spawn(async move {
        loop {
            service.count(50_000);
            sleep(Duration::from_millis(2)).await;
        }
    });
    let reads = tokio::spawn(async move {
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(4) {
            quick.next().await.expect("the quick one was cut off");
        }
        quick
    });
    let begun = Instant::now();
    // The daemon waits for it some hundred milliseconds for a frame at most, far less than the
    // time it has. But more always waits for it, whatever is left out.
    while slow.next().await.is_some() {
        assert!(begun.elapsed() < LONG, "it was never cut off");
        sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(logs.matching(&["WARN", "has not caught up"]).len(), 1);
    let _quick = reads.await.unwrap();
    telling.abort();
    assert!(logs.matching(&["in time"]).len() == 1, "only the slow one");
}
