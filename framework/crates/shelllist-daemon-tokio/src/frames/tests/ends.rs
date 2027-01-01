//! How a connection ends.
use super::*;

#[tokio::test]
async fn a_bad_frame_closes_the_connection() {
    let whole = bytes(&unlock(2, PASSPHRASE));
    let mut kind = whole.clone();
    kind[4] = 9;
    let mut target = bytes(&Outgoing::stop(1));
    target[6] = 1;
    let mut with_body = bytes(&Outgoing::stop(1));
    with_body[3] = 1;
    for (bad, reason) in [
        (kind, "no known kind"),
        (target, "a method where none belongs"),
        (with_body, "a body where none belongs"),
    ] {
        let (logs, _capture) = Logs::start();
        let door = Door::usual().await;
        let mut peer = door.caller().await;
        peer.is_heard(1).await;
        // What comes after it is not looked at.
        let sent = [bad, bytes(&unlock(3, PASSPHRASE))].concat();
        peer.stream.write_all(&sent).await.unwrap();
        peer.is_closed().await;
        assert_eq!(logs.matching(&["WARN", reason]).len(), 1, "{reason}");
    }
}

#[tokio::test]
async fn a_frame_that_is_cut_short_is_not_carried_out() {
    let whole = bytes(&Outgoing::call(1, WORK, body(&Work::Finish)));
    for length in [1, HEADER_BYTES, whole.len() - 1] {
        let (logs, _capture) = Logs::start();
        let door = Door::usual().await;
        let mut peer = door.caller().await;
        peer.stream.write_all(&whole[..length]).await.unwrap();
        peer.stream.shutdown().await.unwrap();
        peer.is_closed().await;
        assert_eq!(logs.matching(&["WARN", "inside a frame"]).len(), 1);
        let service = door.closed().await;
        assert_eq!(service.begun.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn a_caller_that_leaves_is_told_to_the_service_and_its_effects_go_on() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let service = &door.service;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    peer.count(1).await;
    peer.work(2, Work::Finish).await;
    service.begun(1).await;
    peer.stream.shutdown().await.unwrap();
    peer.is_closed().await;
    service.watchers(0).await;
    until(|| service.gone.lock().unwrap().len() == 1).await;
    assert_eq!(service.ended.load(Ordering::SeqCst), 0);
    assert_eq!(logs.matching(&["work", "connection closed"]).len(), 1);
    // And once more, because it can have claimed something since.
    service.go.notify_one();
    service.ended(1).await;
    until(|| service.gone.lock().unwrap().len() == 2).await;
    let gone = service.gone.lock().unwrap().clone();
    assert_eq!(gone[0], gone[1]);
}

#[tokio::test]
async fn a_read_ends_with_its_caller() {
    let service = Service {
        execution: ExecutionMode::Read,
        ..Service::new()
    };
    let door = Door::open(service, FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    door.service.begun(1).await;
    drop(peer);
    door.service.ended(1).await;
}

/// Each of them would be an answer that waits. They are not taken without end.
#[tokio::test]
async fn a_caller_that_asks_and_never_reads_is_held_back_and_cut_off() {
    let limits = FrameLimits {
        write: SOON,
        ..FrameLimits::default()
    };
    let (logs, _capture) = Logs::start();
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    let many: Vec<u8> = (1..100_000)
        .flat_map(|number| bytes(&Outgoing::call(number, 99, body(&()))))
        .collect();
    let written = timeout(LONG, peer.stream.write_all(&many)).await;
    assert!(written.unwrap().is_err(), "all was taken");
    assert_eq!(logs.matching(&["WARN", "in time"]).len(), 1);
}

#[tokio::test]
async fn a_daemon_that_goes_away_ends_watches_answers_calls_and_begins_nothing() {
    let mut door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    peer.count(1).await;
    peer.work(2, Work::Finish).await;
    door.service.begun(1).await;
    // One that has not said who it is does not hold it up.
    let mut unopened = door.stream().await;
    door.stop();
    assert_eq!(peer.ended(1).await, Ended::Closing);
    peer.work(3, Work::Finish).await;
    assert_eq!(peer.refused(3).await, Refused::NotDone(NotDone::Stopping));
    peer.watch(4, &Part::Numbers).await;
    assert_eq!(peer.ended(4).await, Ended::Closing);
    all(&mut unopened).await;
    let refused = UnixStream::connect(&door.path).await.unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::ConnectionRefused);
    let next = FrameListener::bind(&door.folder.0, "test").await;
    assert!(next.is_err(), "two daemons at once");
    door.service.go.notify_one();
    assert_eq!(peer.answer::<Vec<u8>, Never>(2).await, Ok(vec![7; 3]));
    peer.is_closed().await;
    let service = door.closed().await;
    assert_eq!(service.begun.load(Ordering::SeqCst), 1);
    assert_eq!(service.gone.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_daemon_that_goes_away_does_not_wait_for_ever() {
    let limits = FrameLimits {
        closing: SOON,
        ..FrameLimits::default()
    };
    let mut door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    door.service.begun(1).await;
    let begun = Instant::now();
    door.stop();
    // Without an answer: the caller finds out by itself that it does not know.
    peer.is_closed().await;
    assert!((SOON..LONG).contains(&begun.elapsed()));
    door.closed().await;
}

/// A daemon that drops the listener instead of stopping it still cleans up.
#[tokio::test]
async fn the_service_hears_of_a_connection_that_was_dropped() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.is_heard(1).await;
    door.serving.abort();
    peer.is_closed().await;
    until(|| door.service.gone.lock().unwrap().len() == 1).await;
}

#[tokio::test]
async fn limits_of_nothing_are_refused() {
    let folder = Directory::new();
    let listener = FrameListener::bind(&folder.0, "test").await.unwrap();
    let limits = FrameLimits {
        watches: 0,
        ..FrameLimits::default()
    };
    let serving = listener.serve(Arc::new(Service::new()), limits, future::pending());
    assert!(serving.await.is_err());
}
