//! One question, one answer.
use super::*;

fn served_at_once(at_once: usize) -> Service {
    Service {
        at_once,
        ..Service::new()
    }
}

#[tokio::test]
async fn answers_come_when_they_are_ready_and_say_whose_they_are() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    door.service.begun(1).await;
    peer.send(unlock(2, PASSPHRASE)).await;
    peer.send(unlock(3, "wrong")).await;
    for _ in 0..2 {
        let (header, body) = peer.next().await.unwrap();
        let answer = body.read::<Answer<(), NotUnlocked>>().unwrap();
        match header.number() {
            2 => assert_eq!(answer, Ok(())),
            3 => assert_eq!(answer, Err(Refused::Said(NotUnlocked::Wrong))),
            other => panic!("{other}"),
        }
    }
    door.service.go.notify_one();
    assert_eq!(peer.answer::<Vec<u8>, Never>(1).await, Ok(vec![7; 3]));
}

#[tokio::test]
async fn a_number_that_is_not_above_the_earlier_ones_closes_the_connection() {
    for second in [5, 4] {
        let (logs, _capture) = Logs::start();
        let door = Door::usual().await;
        let mut peer = door.caller().await;
        peer.is_heard(5).await;
        peer.send(unlock(second, PASSPHRASE)).await;
        peer.is_closed().await;
        let lines = logs.matching(&["WARN", "not above all earlier ones"]);
        assert_eq!(lines.len(), 1);
        // The others of this daemon are not concerned.
        door.caller().await.is_heard(5).await;
    }
}

#[tokio::test]
async fn a_body_over_its_limit_is_refused_and_the_next_frame_is_read() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    let large = body(&"x".repeat(100_000));
    let mut sent = bytes(&Outgoing::call(1, UNLOCK, large));
    sent.extend(bytes(&unlock(2, PASSPHRASE)));
    peer.stream.write_all(&sent).await.unwrap();
    assert_eq!(
        peer.refused(1).await,
        Refused::NotDone(NotDone::TooLarge { most: MOST })
    );
    assert_eq!(peer.answer::<(), NotUnlocked>(2).await, Ok(()));

    let large = body(&"x".repeat(1_000));
    peer.send(Outgoing::watch(3, COUNT, large)).await;
    let refused = Refused::NotDone(NotDone::TooLarge { most: MOST });
    assert_eq!(peer.ended(3).await, Ended::Refused(refused));
    peer.is_heard(4).await;
}

#[tokio::test]
async fn what_nobody_serves_is_said_and_the_connection_goes_on() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.send(Outgoing::call(1, 77, body(&"x".repeat(1_000))))
        .await;
    assert_eq!(peer.refused(1).await, Refused::NotDone(NotDone::NotServed));
    peer.send(Outgoing::watch(2, 77, body(&1))).await;
    let refused = Refused::NotDone(NotDone::NotServed);
    assert_eq!(peer.ended(2).await, Ended::Refused(refused));
    peer.is_heard(3).await;
}

#[tokio::test]
async fn parameters_of_another_type_are_refused_before_anything_is_done() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.send(Outgoing::call(1, UNLOCK, body(&9_u8))).await;
    assert_eq!(peer.refused(1).await, Refused::NotDone(NotDone::Unreadable));
    peer.is_heard(2).await;
}

#[tokio::test]
async fn too_many_calls_of_one_caller_are_turned_away() {
    let door = Door::open(served_at_once(2), FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    peer.work(2, Work::Finish).await;
    door.service.begun(2).await;
    peer.work(3, Work::Finish).await;
    assert_eq!(peer.refused(3).await, Refused::NotDone(NotDone::Busy));
    // Of this caller only.
    door.caller().await.is_heard(1).await;
    door.service.go.notify_one();
    let (header, _) = peer.next().await.unwrap();
    assert!(matches!(header, FromDaemon::Answer { number: 1 | 2 }));
    peer.is_heard(4).await;
    assert_eq!(door.service.begun.load(Ordering::SeqCst), 2);
}

/// Otherwise somebody who never reads could have any number of answers kept.
#[tokio::test]
async fn a_call_counts_until_its_answer_is_written() {
    let door = Door::open(served_at_once(1), FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.watch(1, &Part::Numbers).await;
    door.service.watchers(1).await;
    // More than the socket takes, and nobody reads it. Everything else waits behind it.
    door.service.count(2 * 1024 * 1024);
    peer.work(2, Work::Finish).await;
    door.service.begun(1).await;
    door.service.go.notify_one();
    door.service.ended(1).await;
    sleep(SOON).await;
    peer.work(3, Work::Finish).await;
    sleep(SOON).await;
    assert_eq!(peer.count(1).await, 0);
    assert_eq!(peer.count(1).await, 1);
    assert!(peer.answer::<Vec<u8>, Never>(2).await.is_ok());
    assert_eq!(peer.refused(3).await, Refused::NotDone(NotDone::Busy));
    peer.is_heard(4).await;
}

#[tokio::test]
async fn too_many_calls_in_all_are_turned_away() {
    let limits = FrameLimits {
        calls: 1,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut first = door.caller().await;
    first.work(1, Work::Finish).await;
    door.service.begun(1).await;
    let mut second = door.caller().await;
    second.send(unlock(1, PASSPHRASE)).await;
    assert_eq!(second.refused(1).await, Refused::NotDone(NotDone::Busy));
}

/// An effect goes on when nobody waits any more, and counts until it ends.
#[tokio::test]
async fn a_stop_before_the_answer_is_the_end_and_an_effect_goes_on() {
    let limits = FrameLimits {
        abandoned: 1,
        ..FrameLimits::default()
    };
    let (logs, _capture) = Logs::start();
    let door = Door::open(Service::new(), limits).await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    door.service.begun(1).await;
    peer.send(Outgoing::stop(1)).await;
    assert_eq!(peer.ended(1).await, Ended::Stopped);
    until(|| !logs.matching(&["stopped by its caller", "work"]).is_empty()).await;
    assert_eq!(door.service.ended.load(Ordering::SeqCst), 0);
    // As much of it as there may be.
    peer.send(unlock(2, PASSPHRASE)).await;
    assert_eq!(peer.refused(2).await, Refused::NotDone(NotDone::Busy));
    door.service.go.notify_one();
    door.service.ended(1).await;
    until(|| !logs.matching(&["completed after its reply"]).is_empty()).await;
    sleep(Duration::from_millis(5)).await;
    peer.is_heard(3).await;
    // A second stop has crossed with the end.
    peer.send(Outgoing::stop(1)).await;
    peer.is_heard(4).await;
}

#[tokio::test]
async fn a_stop_before_the_answer_drops_a_read() {
    let service = Service {
        execution: ExecutionMode::Read,
        ..Service::new()
    };
    let door = Door::open(service, FrameLimits::default()).await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Finish).await;
    door.service.begun(1).await;
    peer.send(Outgoing::stop(1)).await;
    assert_eq!(peer.ended(1).await, Ended::Stopped);
    door.service.ended(1).await;
    peer.is_heard(2).await;
}

#[tokio::test]
async fn a_stop_after_the_answer_means_nothing() {
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.is_heard(1).await;
    peer.send(Outgoing::stop(1)).await;
    peer.is_heard(2).await;
}

#[tokio::test]
async fn a_stop_for_a_number_that_was_never_used_closes_the_connection() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.is_heard(1).await;
    peer.send(Outgoing::stop(2)).await;
    peer.is_closed().await;
    assert_eq!(logs.matching(&["WARN", "never used"]).len(), 1);
}

#[tokio::test]
async fn a_call_that_takes_too_long_is_answered_as_unknown() {
    for (execution, goes_on) in [(ExecutionMode::Effect, true), (ExecutionMode::Read, false)] {
        let service = Service {
            execution,
            time: 50,
            ..Service::new()
        };
        let door = Door::open(service, FrameLimits::default()).await;
        let mut peer = door.caller().await;
        peer.work(1, Work::Finish).await;
        assert_eq!(peer.refused(1).await, Refused::Unknown(Unknown::Late));
        if goes_on {
            assert_eq!(door.service.ended.load(Ordering::SeqCst), 0);
            door.service.go.notify_one();
        }
        door.service.ended(1).await;
        // The late answer is not sent.
        peer.is_heard(2).await;
    }
}

#[tokio::test]
async fn a_lost_result_is_told_as_a_type_and_the_journal_has_the_ticket() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.work(1, Work::Large).await;
    door.service.go.notify_one();
    assert_eq!(peer.refused(1).await, Refused::Unknown(Unknown::TooLarge));
    peer.work(2, Work::Panic).await;
    door.service.go.notify_one();
    let Refused::Unknown(Unknown::Broke { ticket }) = peer.refused(2).await else {
        panic!("another refusal");
    };
    let ticket = format!("ticket={ticket}");
    assert_eq!(logs.matching(&["ERROR", &ticket, "work"]).len(), 1);
    peer.is_heard(3).await;
}

#[test]
fn a_method_without_a_policy_has_limits_all_the_same() {
    let served = ServedMethod::new("a", None, None);
    assert_eq!(served.policy.execution, ExecutionMode::Effect);
    assert_eq!(served.policy.ack_budget_ms, 30_000);
    assert!(served.policy.max_owner_in_flight > 0);
}

#[test]
fn tickets_go_up_and_go_on_after_a_restart() {
    let first = new_ticket();
    assert!(new_ticket() > first);
    // In milliseconds since 1970, so above any that was given a moment before the start.
    assert!(first > 1_700_000_000_000);
}

/// Parameters, refusals, panics, mistakes and a connection that breaks: the passphrase is in no
/// line. The frames have it, so that the test would see it if it were.
#[tokio::test]
async fn nothing_of_a_secret_parameter_is_in_the_journal_or_in_an_error() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    let mut peer = door.caller().await;
    peer.is_heard(1).await;
    // The service panics with the passphrase in its text.
    peer.send(unlock(2, "")).await;
    let refused = peer.refused(2).await;
    assert!(matches!(refused, Refused::Unknown(Unknown::Broke { .. })));
    peer.watch(3, &Part::Panic(PASSPHRASE.into())).await;
    let ended = peer.ended(3).await;
    assert!(matches!(ended, Ended::Refused(Refused::Failed { .. })));
    // Where a type, a method, a number or a frame is wrong.
    peer.send(Outgoing::call(4, UNLOCK, body(&(9_u64, PASSPHRASE))))
        .await;
    let unreadable = peer.answer::<(), NotUnlocked>(4).await;
    peer.send(Outgoing::call(5, WORK, body(&PASSPHRASE))).await;
    let broken = peer.refused(5).await;
    peer.send(Outgoing::call(6, 99, body(&PASSPHRASE))).await;
    let unserved = peer.refused(6).await;
    peer.send(Outgoing::call(7, UNLOCK, body(&PASSPHRASE.repeat(20))))
        .await;
    let large = peer.refused(7).await;
    peer.send(unlock(7, PASSPHRASE)).await;
    peer.is_closed().await;
    let mut peer = door.caller().await;
    peer.is_heard(1).await;
    peer.stream.write_all(PASSPHRASE.as_bytes()).await.unwrap();
    peer.is_closed().await;
    door.closed().await;

    let said = format!("{refused:?} {ended:?} {unreadable:?} {broken:?} {unserved:?} {large:?}");
    let lines = logs.matching(&[]);
    assert!(lines.len() >= 6, "{lines:?}");
    for word in PASSPHRASE.split(' ') {
        assert!(!said.contains(word), "{said}");
        assert!(logs.matching(&[word]).is_empty(), "{lines:?}");
    }
}

/// On several threads, where a stop, an answer, an event and an end really cross.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whatever_crosses_every_number_has_one_last_frame() {
    const ROUNDS: u64 = 300;
    let door = Arc::new(Door::usual().await);
    let counting = {
        let service = door.service.clone();
        tokio::spawn(async move {
            loop {
                service.count(50);
                tokio::task::yield_now().await;
            }
        })
    };
    let callers = (0..4).map(|_| {
        let door = door.clone();
        tokio::spawn(async move {
            let mut peer = door.caller().await;
            for round in 0..ROUNDS {
                let (call, watch) = (2 * round + 1, 2 * round + 2);
                peer.send(unlock(call, PASSPHRASE)).await;
                peer.watch(watch, &Part::Numbers).await;
                if round % 2 == 0 {
                    peer.send(Outgoing::stop(call)).await;
                }
                peer.send(Outgoing::stop(watch)).await;
                let (mut lasts, mut events) = (Vec::new(), 0);
                while lasts.len() < 2 {
                    let (header, body) = peer.next().await.unwrap();
                    assert!(!lasts.contains(&header.number()), "after the last one");
                    match header {
                        FromDaemon::Event { number } => {
                            assert_eq!(number, watch);
                            let event = body.read::<Event<(u64, Vec<u8>)>>().unwrap();
                            assert!(events > 0 || matches!(event, Event::State(_)));
                            events += 1;
                        }
                        FromDaemon::Answer { number } => {
                            assert_eq!(number, call);
                            let answer = body.read::<Answer<(), NotUnlocked>>();
                            assert_eq!(answer, Ok(Ok(())));
                            lasts.push(number);
                        }
                        FromDaemon::Ended { number } => {
                            assert!(number == watch || round % 2 == 0);
                            let ended = body.read::<Ended<NotWatched>>();
                            assert_eq!(ended, Ok(Ended::Stopped));
                            lasts.push(number);
                        }
                    }
                }
            }
            peer.is_heard(2 * ROUNDS + 1).await;
        })
    });
    for caller in callers.collect::<Vec<_>>() {
        timeout(3 * LONG, caller).await.unwrap().unwrap();
    }
    counting.abort();
}
