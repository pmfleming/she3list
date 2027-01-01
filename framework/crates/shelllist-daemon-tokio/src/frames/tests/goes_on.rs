//! Work that goes on after its answer: a stream follows under the number of the call.
use super::*;

#[tokio::test]
async fn a_result_is_followed_by_the_stream_and_its_end_is_the_last_frame() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.start(1, &Start::Go(Part::Done)).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(1).await, Ok(5));
    assert_eq!(peer.count(1).await, 0, "the whole state first");
    assert_eq!(peer.count(1).await, 99);
    assert_eq!(peer.ended(1).await, Ended::Finished);
    peer.is_heard(2).await;

    // It is a watch like any other: with its own refusals, and until a `Stop`.
    peer.start(3, &Start::Go(Part::Refuse)).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(3).await, Ok(5));
    let said = Refused::Said(NotWatched::NoSuchPart);
    assert_eq!(peer.ended(3).await, Ended::Refused(said));
    peer.start(4, &Start::Go(Part::Numbers)).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(4).await, Ok(5));
    assert_eq!(peer.count(4).await, 0);
    door.service.count(0);
    assert_eq!(peer.count(4).await, 1);
    peer.send(Outgoing::stop(4)).await;
    assert_eq!(peer.ended(4).await, Ended::Stopped);
    door.service.watchers(0).await;
    peer.is_heard(5).await;
}

#[tokio::test]
async fn after_a_refusal_nothing_follows() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    // The daemon's own, although it had said what would follow.
    peer.start(1, &Start::Refuse).await;
    let refused = Err(Refused::Said(NotUnlocked::Wrong));
    assert_eq!(peer.answer::<u8, NotUnlocked>(1).await, refused);
    peer.is_heard(2).await;
    // And one of the listener.
    peer.send(Outgoing::call(3, START, body(&"x".repeat(1_000))))
        .await;
    let large = Refused::NotDone(NotDone::TooLarge { most: MOST });
    assert_eq!(peer.refused(3).await, large);
    peer.is_heard(4).await;
    assert_eq!(door.service.watched.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_daemon_that_does_not_say_what_follows_still_ends_the_number() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.start(1, &Start::Forget).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(1).await, Ok(5));
    assert_eq!(peer.ended(1).await, Ended::Finished);
    // What it says cannot be written: that is a fault, and the journal has it.
    peer.start(2, &Start::Large).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(2).await, Ok(5));
    let Ended::Refused(Refused::Failed { ticket }) = peer.ended(2).await else {
        panic!("another end");
    };
    let ticket = format!("ticket={ticket}");
    assert_eq!(logs.matching(&["ERROR", &ticket, "start"]).len(), 1);
    peer.is_heard(3).await;
}

#[tokio::test]
async fn another_stream_than_the_declared_one_does_not_follow() {
    let (logs, _capture) = Logs::start();
    let service = Service {
        then: COUNT + 1,
        ..Service::new()
    };
    let door = Door::open(service, FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.start(1, &Start::Go(Part::Numbers)).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(1).await, Ok(5));
    let ended = peer.ended(1).await;
    let failed = matches!(ended, Ended::Refused(Refused::Failed { .. }));
    assert!(failed, "{ended:?}");
    assert_eq!(logs.matching(&["ERROR", "start"]).len(), 1);
    assert_eq!(door.service.watched.load(Ordering::SeqCst), 0);
    peer.is_heard(2).await;
}

#[tokio::test]
async fn a_daemon_that_goes_away_ends_what_follows_too() {
    let mut door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.start(1, &Start::Go(Part::Numbers)).await;
    assert_eq!(peer.answer::<u8, NotUnlocked>(1).await, Ok(5));
    assert_eq!(peer.count(1).await, 0);
    door.stop();
    assert_eq!(peer.ended(1).await, Ended::Closing);
    peer.is_closed().await;
    door.closed().await;
}
