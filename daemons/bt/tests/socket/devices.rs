//! What is done with a device, from the answer that it has begun to its end.
use bt_api::{
    bluetooth::{
        CancelOperation, GetRequests, GetSnapshot, OperateDevice, OperationProgress,
        OperationStatus, Power, StartScan, UpdateDevicePolicy, UpdateManagement,
    },
    model::{AudioRoute, DeviceState, NoiseMode, Seen},
    params::{
        self, DeviceOperation, DeviceOperationParams, DevicePolicyChange, DevicePolicyUpdate,
        ManagementChange, RequestParams,
    },
    refusals::{Fault, NoRequest, NotBegun, Trouble},
    requests::{Operation, Stage},
};
use shelllist_daemon_core::socket::{Ended, Event, NotDone, Refused};

use super::{
    ATTIC, BELL, Caller, KEYBOARD, LANTERN, NOBODY, Program, Story, answer, ask,
    bluez::{self, Connects, Error},
    device, enters,
    peer::{self, Asked},
    until,
};

const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

fn with(key: &str, operation: DeviceOperation) -> DeviceOperationParams {
    DeviceOperationParams {
        key: key.into(),
        operation,
    }
}

/// Does it, hears all that is told of it, and gives its last state. `stages` are those that
/// it passes, in this order; a reader may miss some.
async fn operate(
    caller: &mut Caller,
    params: &DeviceOperationParams,
    stages: &[Stage],
) -> Operation {
    let mut asked = caller.ask::<OperateDevice>(params).await.unwrap();
    let begun = asked.answer().await.unwrap().unwrap();
    assert_eq!((begun.stage, begun.revision), (Stage::Queued, 1));
    assert_eq!(begun.device_key, params.key);
    assert_eq!(begun.kind, params.operation.kind());
    let mut told = asked.then();
    let (mut last, mut expected) = (begun, stages.iter());
    loop {
        match told.next().await.unwrap() {
            Ok(Event::State(now)) => {
                assert!(now.revision >= last.revision, "{now:?} after {last:?}");
                assert!(!last.stage.is_over(), "{now:?} after {last:?}");
                let before = [Stage::Queued, Stage::Running].contains(&now.stage);
                let fits = before || now.stage.is_over() || expected.any(|it| *it == now.stage);
                assert!(fits, "{:?} is not among {stages:?}", now.stage);
                last = now;
            }
            Ok(missed) => panic!("{missed:?}"),
            Err(ended) => {
                assert_eq!(ended, Ended::Finished);
                assert!(last.stage.is_over(), "{last:?}");
                return last;
            }
        }
    }
}

async fn completes(
    caller: &mut Caller,
    params: &DeviceOperationParams,
    stages: &[Stage],
) -> DeviceState {
    let ended = operate(caller, params, stages).await;
    assert_eq!(ended.stage, Stage::Completed, "{params:?}");
    let after = ended.snapshot.unwrap();
    let mut devices = after.devices.iter();
    let after = devices.find(|it| it.key == params.key).unwrap();
    after.state.clone()
}

async fn fails(caller: &mut Caller, params: &DeviceOperationParams, stages: &[Stage]) -> Fault {
    let ended = operate(caller, params, stages).await;
    assert_eq!(ended.snapshot, None);
    match ended.stage {
        Stage::Failed(fault) => fault,
        other => panic!("{params:?}: {other:?}"),
    }
}

#[tokio::test]
async fn everything_that_can_be_done_with_a_device() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let lantern = story.device(LANTERN).await;
    let paired = completes(
        &mut story.caller,
        &with(&keyboard, DeviceOperation::PAIR),
        &[
            Stage::Pairing,
            Stage::Trusting,
            Stage::Connecting,
            Stage::ResolvingServices,
        ],
    )
    .await;
    assert!(paired.paired && paired.trusted && paired.connected);

    let connect = DeviceOperation::Connect {
        power_on: Some(true),
        trust: true,
        wait_for_services: Some(true),
    };
    let stages = [Stage::Trusting, Stage::Connecting, Stage::ResolvingServices];
    let now = completes(&mut story.caller, &with(&lantern, connect), &stages).await;
    assert!(now.connected && now.trusted);
    let disconnect = with(&lantern, DeviceOperation::Disconnect);
    let now = completes(&mut story.caller, &disconnect, &[]).await;
    assert!(!now.connected && now.trusted);
    let connect = DeviceOperation::Connect {
        power_on: None,
        trust: false,
        wait_for_services: Some(false),
    };
    let stages = [Stage::Connecting];
    let now = completes(&mut story.caller, &with(&lantern, connect), &stages).await;
    assert!(now.connected);

    for (operation, holds) in [
        (
            DeviceOperation::SetTrusted(false),
            (|it| !it.trusted) as fn(&DeviceState) -> bool,
        ),
        (DeviceOperation::SetBlocked(true), |it| it.blocked),
        (DeviceOperation::SetBlocked(false), |it| !it.blocked),
        (DeviceOperation::SetWakeAllowed(true), |it| {
            it.wake_allowed == Some(true)
        }),
    ] {
        let params = with(&lantern, operation);
        let now = completes(&mut story.caller, &params, &[]).await;
        assert!(holds(&now), "{params:?}: {now:?}");
    }
    let rename = DeviceOperation::SetAlias("Lantern \"é\"".into());
    completes(&mut story.caller, &with(&lantern, rename), &[]).await;
    story
        .until_state(|it| device(it, LANTERN).identity.alias == "Lantern \"é\"")
        .await;
    let reset = with(&lantern, DeviceOperation::ResetAlias);
    completes(&mut story.caller, &reset, &[]).await;
    story
        .until_state(|it| device(it, LANTERN).identity.alias == "Paper Lantern")
        .await;

    let remove = with(&lantern, DeviceOperation::Remove);
    let ended = operate(&mut story.caller, &remove, &[]).await;
    assert_eq!(ended.stage, Stage::Completed);
    let gone = |it: &bt_api::model::Snapshot| it.devices.iter().all(|it| it.key != lantern);
    assert!(gone(&ended.snapshot.unwrap()));
    story.until_state(gone).await;
}

#[tokio::test]
async fn every_way_to_fail_has_its_word() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let connect = with(&lantern, DeviceOperation::CONNECT);
    for (error, word) in [
        (
            Error::AuthenticationFailed as fn(_) -> _,
            Some(Trouble::Rejected),
        ),
        (Error::AuthenticationTimeout, Some(Trouble::Late)),
        (Error::DoesNotExist, Some(Trouble::NotThere)),
        (Error::NotReady, Some(Trouble::BluezAway)),
        (Error::InvalidArguments, Some(Trouble::NotTaken)),
        (Error::Failed, None),
    ] {
        story.connects(Connects::With(error));
        let fault = fails(&mut story.caller, &connect, &[Stage::Connecting]).await;
        match word {
            Some(word) => assert_eq!(fault, Fault::Said(word)),
            None => assert!(matches!(fault, Fault::Failed { ticket: 1.. }), "{fault:?}"),
        }
    }
    story.connects(Connects::Well);

    let without_power = DeviceOperation::Connect {
        power_on: Some(false),
        trust: false,
        wait_for_services: None,
    };
    let provision = |key: &str| {
        let anti_spoofing_public_key = Some(super::fast_pair::PUBLIC_KEY.into());
        let operation = DeviceOperation::ProvisionFastPair {
            anti_spoofing_public_key,
        };
        with(key, operation)
    };
    // The lantern is not heard as a device of Fast Pair, and has no channel for its controls.
    for (params, word) in [
        (with(NOBODY, DeviceOperation::CONNECT), Trouble::NotThere),
        (with(&bell, without_power), Trouble::PoweredOff),
        (provision(&lantern), Trouble::NotJustPaired),
        (
            with(&lantern, DeviceOperation::SetMultipoint(true)),
            Trouble::NoControl,
        ),
        (
            with(&lantern, DeviceOperation::SetNoiseControl(NoiseMode::Off)),
            Trouble::NoControl,
        ),
    ] {
        let fault = fails(&mut story.caller, &params, &[]).await;
        assert_eq!(fault, Fault::Said(word), "{params:?}");
    }
    let attic = story.state().await;
    assert!(!super::adapter(&attic, ATTIC).powered);

    // A key is for a device that is paired and not blocked.
    let keyboard = story.finds(KEYBOARD).await;
    let fault = fails(&mut story.caller, &provision(&keyboard), &[]).await;
    assert_eq!(fault, Fault::Said(Trouble::NotPaired));
    let blocked = with(&lantern, DeviceOperation::SetBlocked(true));
    completes(&mut story.caller, &blocked, &[]).await;
    let fault = fails(&mut story.caller, &provision(&lantern), &[]).await;
    assert_eq!(fault, Fault::Said(Trouble::Blocked));

    let off = DevicePolicyUpdate {
        key: lantern.clone(),
        changes: DevicePolicyChange {
            fast_pair_controls_enabled: Some(Some(false)),
            ..DevicePolicyChange::default()
        },
    };
    ask::<UpdateDevicePolicy>(&mut story.caller, &off).await;
    let multipoint = with(&lantern, DeviceOperation::SetMultipoint(true));
    let fault = fails(&mut story.caller, &multipoint, &[]).await;
    assert_eq!(fault, Fault::Said(Trouble::ControlsOff));
}

#[tokio::test]
async fn an_operation_belongs_to_whoever_began_it() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let mut other = story.other().await;
    story.connects(Connects::Never);
    let connect = with(&lantern, DeviceOperation::CONNECT);
    let mut asked = story.caller.ask::<OperateDevice>(&connect).await.unwrap();
    let begun = asked.answer().await.unwrap().unwrap();
    let mut told = asked.then();
    let connecting = told.until(|it| it.stage == Stage::Connecting).await;
    let connecting = connecting.unwrap();

    // One at a time for each device, whoever asks.
    for caller in [&mut story.caller, &mut other] {
        let answer = answer::<OperateDevice>(caller, &connect).await;
        assert_eq!(answer, Err(Refused::Said(NotBegun::DeviceBusy)));
    }
    let which = RequestParams {
        request_id: begun.request_id.clone(),
    };
    let now = ask::<OperationStatus>(&mut story.caller, &which).await;
    assert_eq!(now, connecting);
    let of_mine = ask::<GetRequests>(&mut story.caller, &()).await.operations;
    assert_eq!(of_mine.active, [connecting]);
    assert!(of_mine.recent.is_empty());

    // The other one cannot see it, follow it or stop it.
    let of_others = ask::<GetRequests>(&mut other, &()).await.operations;
    assert!(of_others.active.is_empty() && of_others.recent.is_empty());
    let answer_to_other = answer::<OperationStatus>(&mut other, &which).await;
    assert_eq!(answer_to_other, Err(NOT_KNOWN));
    let answer_to_other = answer::<CancelOperation>(&mut other, &which).await;
    assert_eq!(answer_to_other, Err(NOT_KNOWN));
    let mut foreign = other.watch::<OperationProgress>(&begun.request_id).await;
    let end = foreign.as_mut().unwrap().end().await.unwrap();
    assert_eq!(end, Ended::Refused(NOT_KNOWN));

    // To stop watching stops nothing.
    story.caller.stop(told).await.unwrap();
    let now = ask::<OperationStatus>(&mut story.caller, &which).await;
    assert_eq!(now.stage, Stage::Connecting);
    let mut again = story
        .caller
        .watch::<OperationProgress>(&begun.request_id)
        .await;
    let again = again.as_mut().unwrap();
    assert_eq!(again.state().await.unwrap(), now);
    let cancelled = ask::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(cancelled.stage, Stage::Cancelled);
    assert_eq!(again.state().await.unwrap(), cancelled);
    assert_eq!(again.end().await.unwrap(), Ended::Finished);

    // It is still known, and cannot be stopped twice.
    let late = ask::<OperationStatus>(&mut story.caller, &which).await;
    assert_eq!(late, cancelled);
    let twice = answer::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(twice, Err(NOT_KNOWN));
    for request_id in ["", "operation-nobody"] {
        let request_id = request_id.into();
        let which = RequestParams { request_id };
        let answer = answer::<OperationStatus>(&mut story.caller, &which).await;
        assert_eq!(answer, Err(NOT_KNOWN));
    }

    // It ends with its connection, and the device is free again.
    let mut asked = other.ask::<OperateDevice>(&connect).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    drop((asked, other));
    story.connects(Connects::Well);
    until("the device is free", async || {
        let answer = answer::<OperateDevice>(&mut story.caller, &connect).await;
        answer.is_ok()
    })
    .await;
}

/// The daemon is killed as soon as it has said that a policy is kept.
#[tokio::test]
async fn a_policy_is_kept_from_the_moment_it_is_acknowledged() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let paired = with(&keyboard, DeviceOperation::PAIR);
    let stages = [
        Stage::Pairing,
        Stage::Trusting,
        Stage::Connecting,
        Stage::ResolvingServices,
    ];
    let paired = operate(&mut story.caller, &paired, &stages).await;
    assert_eq!(paired.stage, Stage::Completed);
    let change = DevicePolicyUpdate {
        key: keyboard.clone(),
        changes: DevicePolicyChange {
            power_on_connect: Some(Some(false)),
            ..DevicePolicyChange::default()
        },
    };
    ask::<UpdateDevicePolicy>(&mut story.caller, &change).await;
    story.begins_again().await;
    let now = story.state().await;
    let now = device(&now, KEYBOARD);
    assert_eq!(now.key, keyboard);
    assert!(!now.policy.power_on_connect);
}

/// What was only heard leaves nothing on the disk, and a policy would not find it again.
#[tokio::test]
async fn only_a_paired_device_has_a_policy_of_its_own() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let change = DevicePolicyUpdate {
        key: keyboard,
        changes: DevicePolicyChange {
            power_on_connect: Some(Some(false)),
            ..DevicePolicyChange::default()
        },
    };
    let answer = answer::<UpdateDevicePolicy>(&mut story.caller, &change).await;
    assert_eq!(answer.unwrap_err(), Refused::Said(Trouble::NotPaired));
}

/// What is done before BlueZ connects a device and after it, as its caller hears it.
#[tokio::test]
async fn that_an_adapter_is_switched_on_and_that_sound_is_waited_for_is_told() {
    let mut story = Story::begins().await;
    let connect = DeviceOperation::Connect {
        power_on: Some(true),
        trust: false,
        wait_for_services: Some(false),
    };
    let bell = with(&story.device(BELL).await, connect);
    story.radio.held.hold("Powered");
    let mut asked = story.caller.ask::<OperateDevice>(&bell).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let mut told = asked.then();
    let on = told.until(|it| it.stage == Stage::PoweringOn).await;
    on.unwrap();
    story.is_held("Powered").await;
    story.radio.held.answer("Powered");
    let last = told.until(|it| it.stage.is_over()).await.unwrap();
    assert_eq!(last.stage, Stage::Completed);

    // Without PipeWire the sound goes nowhere. The device stays connected all the same.
    let lantern = story.device(LANTERN).await;
    let switches = DevicePolicyUpdate {
        key: lantern.clone(),
        changes: DevicePolicyChange {
            audio_route_on_connect: Some(Some(AudioRoute::Switch)),
            ..DevicePolicyChange::default()
        },
    };
    ask::<UpdateDevicePolicy>(&mut story.caller, &switches).await;
    let connect = with(&lantern, DeviceOperation::CONNECT);
    let mut asked = story.caller.ask::<OperateDevice>(&connect).await.unwrap();
    let request_id = asked.answer().await.unwrap().unwrap().request_id;
    let mut told = asked.then();
    let waits = told.until(|it| it.stage == Stage::WaitingForAudio).await;
    waits.unwrap();
    let which = RequestParams { request_id };
    let cancelled = ask::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(cancelled.stage, Stage::Cancelled);
    story
        .until_state(|it| device(it, LANTERN).state.connected)
        .await;
}

/// Both wait until BlueZ has ended the pairing, and hear the same. Later it is over, and there
/// is nothing to cancel.
#[tokio::test]
async fn two_cancellations_at_once_have_one_end() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let pair = with(&keyboard, DeviceOperation::PAIR);
    let held = story.radio.held.clone();
    held.hold("Pair");
    held.hold("CancelPairing");
    let mut asked = story.caller.ask::<OperateDevice>(&pair).await.unwrap();
    let request_id = asked.answer().await.unwrap().unwrap().request_id;
    story.is_held("Pair").await;
    let which = RequestParams { request_id };
    let mut first = story.caller.ask::<CancelOperation>(&which).await.unwrap();
    let mut second = story.caller.ask::<CancelOperation>(&which).await.unwrap();
    story.is_held("CancelPairing").await;
    let now = ask::<OperationStatus>(&mut story.caller, &which).await;
    assert_eq!(now.stage, Stage::Pairing);
    let busy = answer::<OperateDevice>(&mut story.caller, &pair).await;
    assert_eq!(busy, Err(Refused::Said(NotBegun::DeviceBusy)));

    held.answer("CancelPairing");
    let first = first.answer().await.unwrap().unwrap();
    assert_eq!(first.stage, Stage::Cancelled);
    assert_eq!(second.answer().await.unwrap(), Ok(first));
    let third = answer::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(third, Err(NOT_KNOWN));

    // The next pairing is not the one that was cancelled.
    held.answer("Pair");
    let mut asked = story.caller.ask::<OperateDevice>(&pair).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let over = |it: &Operation| it.stage.is_over();
    let last = asked.then().until(over).await.unwrap();
    assert_eq!(last.stage, Stage::Completed);
}

/// The caller goes in the middle of a pairing. The device is free when BlueZ has ended that, or
/// has had enough time for it.
#[tokio::test]
async fn a_pairing_ends_with_its_connection_before_another_one_begins() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let pair = with(&keyboard, DeviceOperation::PAIR);
    let held = story.radio.held.clone();
    for answers in [true, false] {
        held.calls.lock().unwrap().clear();
        held.hold("Pair");
        held.hold("CancelPairing");
        let mut other = story.other().await;
        let mut asked = other.ask::<OperateDevice>(&pair).await.unwrap();
        asked.answer().await.unwrap().unwrap();
        story.is_held("Pair").await;
        drop((asked, other));
        story.is_held("CancelPairing").await;
        let busy = answer::<OperateDevice>(&mut story.caller, &pair).await;
        assert_eq!(busy, Err(Refused::Said(NotBegun::DeviceBusy)));
        let now = story.state().await;
        assert!(!device(&now, KEYBOARD).state.paired);
        if answers {
            held.answer("CancelPairing");
        }
        // Something harmless, which the made-up BlueZ also refuses nobody.
        let trust = with(&keyboard, DeviceOperation::SetTrusted(false));
        let since = std::time::Instant::now();
        let asked = loop {
            let mut asked = story.caller.ask::<OperateDevice>(&trust).await.unwrap();
            if asked.answer().await.unwrap().is_ok() {
                break asked;
            }
            assert!(
                since.elapsed() < peer::PATIENCE,
                "never: the device is free"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        // The made-up device does nothing else while it is busy with the cancellation.
        held.release();
        let over = |it: &Operation| it.stage.is_over();
        let last = asked.then().until(over).await.unwrap();
        assert_eq!(last.stage, Stage::Completed);
    }
}

/// BlueZ does not end a pairing that was given up, and the device is free after five seconds.
/// What the daemon had to say about that one does not hit the next one.
#[tokio::test]
async fn a_pairing_after_one_that_was_left_is_not_cancelled() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    let pair = with(&keyboard, DeviceOperation::PAIR);
    let held = story.radio.held.clone();
    held.hold("Pair");
    held.hold(bluez::LATE_CANCEL);
    held.refuse("CancelPairing");
    let mut asked = story.caller.ask::<OperateDevice>(&pair).await.unwrap();
    let request_id = asked.answer().await.unwrap().unwrap().request_id;
    story.is_held("Pair").await;
    let which = RequestParams { request_id };
    let left = ask::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(left.stage, Stage::Cancelled);

    held.refuse_nothing();
    let mut asked = story.caller.ask::<OperateDevice>(&pair).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    until("the next pairing", async || held.count("Pair") == 2).await;
    held.answer(bluez::LATE_CANCEL);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    held.answer("Pair");
    let over = |it: &Operation| it.stage.is_over();
    let last = asked.then().until(over).await.unwrap();
    assert_eq!(last.stage, Stage::Completed);
}

/// The other side has asked for the pairing. The device is a remembered one from then on, and not
/// only when somebody looks at all of them again.
#[tokio::test]
async fn a_device_is_remembered_from_the_moment_it_is_paired() {
    let mut story = Story::begins().await;
    story.finds(KEYBOARD).await;
    let held = story.radio.held.clone();
    // No snapshot comes to an end.
    held.hold("Modalias");
    let server = story.bluez.object_server();
    let path = bluez::device(bluez::STUDY, KEYBOARD);
    let keyboard = server.interface::<_, bluez::Device>(path).await.unwrap();
    let paired = keyboard.get().await;
    paired.is_paired_from_there(keyboard.signal_emitter()).await;
    let known = story.home.join("state/device-identities.json");
    until("it is on the disk", async || {
        let known = std::fs::read_to_string(&known).unwrap_or_default();
        known.contains("02:00:00:00:00:02")
    })
    .await;
}

/// The daemon listens to BlueZ before it does anything for a caller. What BlueZ says from then on
/// is heard, and it says it once.
#[tokio::test]
async fn nothing_is_missed_from_the_moment_bluez_is_there() {
    let mut story = Story::starts(&["Modalias"]).await;
    let held = story.radio.held.clone();
    let server = story.bluez.object_server();
    let path = bluez::device(bluez::STUDY, KEYBOARD);
    let keyboard = server.interface::<_, bluez::Device>(path).await.unwrap();
    let since = std::time::Instant::now();
    loop {
        // Nothing is changed. Without BlueZ that is refused at once, and with it the answer waits
        // for the list of all that BlueZ has.
        let nothing = ManagementChange::default();
        let asked = story.caller.ask::<UpdateManagement>(&nothing).await;
        let mut asked = asked.unwrap();
        let soon = std::time::Duration::from_secs(2);
        match tokio::time::timeout(soon, asked.answer()).await {
            Ok(away) => assert_eq!(away.unwrap(), Err(Refused::Said(Trouble::BluezAway))),
            Err(_) => break,
        }
        assert!(since.elapsed() < peer::PATIENCE, "never there");
        if held.waiting("Modalias") > 0 {
            held.answer_one("Modalias");
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let heard = keyboard.get().await;
    heard.heard(keyboard.signal_emitter()).await;
    drop(heard);
    held.release();
    story.until_there().await;
    // Only now: what was heard is shown while an adapter searches.
    ask::<StartScan>(&mut story.caller, &Default::default()).await;
    let address = "02:00:00:00:00:02";
    story
        .until_state(|it| it.devices.iter().any(|it| it.identity.address == address))
        .await;
}

/// The caller that pairs says whether the device is trusted then, and if it does not say, the
/// setting for all does. Whom a device pairs with by itself is trusted only by a person.
#[tokio::test]
async fn who_is_trusted_after_a_pairing() {
    let mut story = Story::begins().await;
    let pair = |trust_after_pair| DeviceOperation::Pair {
        power_on: None,
        trust_after_pair,
        fast_pair_anti_spoofing_public_key: None,
    };
    for (for_all, says, trusted) in [
        (false, None, false),
        (false, Some(true), true),
        (true, Some(false), false),
        (true, None, true),
    ] {
        let change = ManagementChange {
            trust_after_pair: Some(for_all),
            ..ManagementChange::default()
        };
        ask::<UpdateManagement>(&mut story.caller, &change).await;
        let keyboard = story.finds(KEYBOARD).await;
        let paired = with(&keyboard, pair(says));
        let stages = [
            Stage::Pairing,
            Stage::Trusting,
            Stage::Connecting,
            Stage::ResolvingServices,
        ];
        let state = completes(&mut story.caller, &paired, &stages).await;
        let wrong = format!("for all {for_all}, the caller says {says:?}");
        assert!(state.paired && state.trusted == trusted, "{wrong}");
        // The next one is a new device.
        let remove = with(&keyboard, DeviceOperation::Remove);
        let removed = operate(&mut story.caller, &remove, &[]).await;
        assert_eq!(removed.stage, Stage::Completed);
        bluez::keyboard_comes(&story.bluez, &story.radio).await;
    }

    story.finds("03").await;
    let server = story.bluez.object_server();
    let path = bluez::device(bluez::STUDY, "03");
    let speaker = server.interface::<_, bluez::Device>(path).await.unwrap();
    let signals = speaker.signal_emitter();
    speaker.get().await.is_paired_from_there(signals).await;
    let paired = story.until_state(|it| device(it, "03").state.paired);
    assert!(!device(&*paired.await, "03").state.trusted);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!speaker.get().await.is_trusted());
}

/// Each operation waits for an answer of BlueZ, and the bus lets one connection wait only for
/// so many. All that is begun fits, and one that came late still finds a place.
#[tokio::test]
async fn all_that_is_begun_fits_on_the_bus() {
    let mut story = Story::begins().await;
    bluez::many(&story.bluez, &story.radio).await;
    let attic = params::SetPowered {
        adapter_key: Some(story.adapter(ATTIC).await),
        powered: true,
    };
    ask::<Power>(&mut story.caller, &attic).await;
    story.until_state(|it| it.devices.len() >= 200).await;
    story.radio.held.hold("Connect");
    let mine = connects_all_it_may(&mut story.caller).await;
    let (mut others, mut of_others) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        let other = Program::begins(&story.home, "devices::another_program_connects").await;
        of_others.push(other.first);
        others.push(other);
    }
    assert_eq!((mine.len(), &*of_others), (16, &[16, 16, 1, 1][..]));
    until("BlueZ has them all", async || {
        story.radio.held.waiting("Connect") == 50
    })
    .await;
    story.radio.held.release();
    have_an_end(mine).await;
    for other in &mut others {
        assert_eq!(other.next().await, other.first);
    }
}

async fn connects_all_it_may(caller: &mut Caller) -> Vec<Asked<OperateDevice>> {
    let Seen::There(now) = ask::<GetSnapshot>(caller, &()).await.seen else {
        panic!("BlueZ is there")
    };
    let mut begun = Vec::new();
    for device in now.devices.iter().filter(|it| it.state.paired) {
        let connect = with(&device.key, DeviceOperation::CONNECT);
        let mut asked = caller.ask::<OperateDevice>(&connect).await.unwrap();
        match asked.answer().await.unwrap() {
            Ok(_) => begun.push(asked),
            // Another program has this one.
            Err(Refused::Said(NotBegun::DeviceBusy)) => {}
            Err(refused) => {
                assert_eq!(refused, Refused::NotDone(NotDone::Busy));
                return begun;
            }
        }
    }
    panic!("the bus would not take them all")
}

async fn have_an_end(begun: Vec<Asked<OperateDevice>>) {
    let late = Stage::Failed(Fault::Said(Trouble::Late));
    for asked in begun {
        let last = asked.then().until(|it| it.stage.is_over()).await.unwrap();
        // On a busy machine the first ones are held for longer than a connection may take.
        assert!([Stage::Completed, late].contains(&last.stage), "{last:?}");
    }
}

/// What another program does. Without one there is nothing to do here.
#[tokio::test]
async fn another_program_connects() {
    let Some(home) = Program::is_this_one() else {
        return;
    };
    let mut caller = enters(&home).await;
    let begun = connects_all_it_may(&mut caller).await;
    let count = begun.len();
    Program::says(count);
    have_an_end(begun).await;
    Program::says(count);
    std::future::pending::<()>().await;
}
