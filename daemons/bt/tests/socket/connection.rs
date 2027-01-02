//! What is the same for every caller: a reader that hangs, the longest answer, and what is
//! told when BlueZ or the daemon goes away.
use std::time::Duration;

use bt_api::{
    BtDaemon,
    audio::SoundSeen,
    bluetooth::{
        AudioChanged, Changed, GetAudio, GetRequests, GetSnapshot, OperateAdapter, OperateDevice,
        PairingPrompts, Power, SendFile, SetAudioDefault, SetAudioProfile, StartScan, StopScan,
        UpdateDevicePolicy, UpdateManagement,
    },
    model::Seen,
    params::{
        self, AdapterOperation, AdapterOperationParams, DeviceOperation, DeviceOperationParams,
        DevicePolicyChange, DevicePolicyUpdate, ManagementChange, SetDefault, SetPowered,
        SetProfile,
    },
    refusals::{Fault, NoScan, NoSound, NotSent, Trouble},
    requests::{Asks, MOST_SEARCHES_OF_ONE, Operation, Prompts, Stage},
};
use rustix::process::{Pid, Signal, kill_process};
use shelllist_daemon_core::{
    api::{Daemon as _, Watch as _},
    field_name,
    socket::{Arrived, Ended, Event, FrameReader, FromDaemon, Outgoing, Refused, Rule, Unknown},
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    time::timeout,
};

use super::{
    KEYBOARD, LANTERN, STUDY, Story, answer, ask,
    bluez::{self, Connects},
    path, peer, program, until,
};

/// Without PipeWire.
#[tokio::test]
async fn nothing_has_sound() {
    let mut story = Story::begins().await;
    let device_key = story.device(LANTERN).await;
    let mut told = story.caller.watch::<AudioChanged>(&()).await.unwrap();
    let away = told.until(|it| it.seen == SoundSeen::Away).await.unwrap();
    let asked = ask::<GetAudio>(&mut story.caller, &()).await;
    assert_eq!(asked, away);

    let profile = |device_key: &str, profile_key: &str, remember| SetProfile {
        device_key: device_key.into(),
        profile_key: profile_key.into(),
        remember,
    };
    let empty = |field| Refused::Invalid {
        field,
        rule: Rule::Empty,
    };
    let away = Refused::Said(NoSound::Away);
    for (set, refused) in [
        (profile(&device_key, "audio-nothing", false), away.clone()),
        (profile(&device_key, "audio-nothing", true), away.clone()),
        (
            profile("", "audio-nothing", false),
            empty(field_name!("device_key")),
        ),
        (
            profile(&device_key, "", false),
            empty(field_name!("profile_key")),
        ),
    ] {
        let answer = answer::<SetAudioProfile>(&mut story.caller, &set).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
    // It was not set, and so it is not remembered.
    let now = story.state().await;
    let policy = &super::device(&now, LANTERN).policy;
    assert_eq!(policy.preferred_audio_profile_key, None);
    for (endpoint_key, refused) in [
        ("audio-nothing", away),
        ("", empty(field_name!("endpoint_key"))),
    ] {
        let set = SetDefault {
            device_key: device_key.clone(),
            endpoint_key: endpoint_key.into(),
        };
        let answer = answer::<SetAudioDefault>(&mut story.caller, &set).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
}

/// It does not read while much changes. Then it hears that it has missed something, and has
/// the whole state. Nobody else waits for it.
#[tokio::test]
async fn a_reader_that_hangs_misses_something_and_then_has_everything() {
    let mut story = Story::begins().await;
    let socket = story.home.join("bt-daemon.sock");
    let (mut hangs, _) = peer::exchange(&socket, &BtDaemon::OPENING).await.unwrap();
    let all = PairingPrompts::write_part(&()).unwrap();
    for part in Outgoing::watch(1, PairingPrompts::NUMBER, all).parts() {
        hangs.write_all(part).await.unwrap();
    }
    let mut reads = story.caller.watch::<PairingPrompts>(&()).await.unwrap();
    reads.state().await.unwrap();

    // The first ones are more than the socket holds, and the others more than the queue of a
    // reader. All that in less than the few seconds that the daemon waits for one.
    let pin = |number: u32| match number {
        1..=4 => format!("{number} {}", "é".repeat(50_000)),
        _ => number.to_string(),
    };
    let shows = |state: &Prompts, number: u32| match &state.open[..] {
        [prompt] => matches!(&prompt.asks, Asks::DisplayPin { pin: shown }
            if *shown.reveal_secret() == pin(number)),
        _ => false,
    };
    const LAST: u32 = 40;
    for number in 1..=LAST {
        let device = path(bluez::STUDY, KEYBOARD);
        let shown = story.bluez_asks("DisplayPinCode", (device, pin(number)));
        shown.await.unwrap().unwrap();
        reads.until(|it| shows(it, number)).await.unwrap();
    }

    let mut reader = FrameReader::<FromDaemon>::new();
    let (mut buffer, mut missed) = (vec![0; 64 * 1024], 0);
    let everything = async {
        loop {
            let count = hangs.read(&mut buffer).await.unwrap();
            assert!(count > 0, "the connection ended");
            let mut bytes = &buffer[..count];
            while let Some(arrived) = reader.feed(&mut bytes, |_| Some(1 << 27)).unwrap() {
                let Arrived::Frame { body, .. } = arrived else {
                    panic!("no frame");
                };
                match PairingPrompts::read_event(&body).unwrap() {
                    Event::Missed(count) => missed += count,
                    Event::State(state) if shows(&state, LAST) => return,
                    Event::State(_) => {}
                }
            }
        }
    };
    timeout(peer::PATIENCE, everything).await.unwrap();
    assert!(missed > 0);
}

/// More devices than anybody has, with the longest names that there can be.
#[tokio::test]
async fn the_longest_state_fits() {
    let mut story = Story::begins().await;
    bluez::many(&story.bluez, &story.radio).await;
    let all = story.until_state(|it| it.devices.len() >= 200).await;
    assert!(all.devices.iter().any(|it| it.identity.name.len() == 248));
    let mut told = story.caller.watch::<Changed>(&()).await.unwrap();
    told.until(|it| matches!(&it.seen, Seen::There(now) if now.devices.len() >= 200))
        .await
        .unwrap();
}

#[tokio::test]
async fn without_bluez_everything_says_so() {
    let mut story = Story::begins().await;
    let study = story.adapter(STUDY).await;
    let lantern = story.device(LANTERN).await;
    let mut told = story.caller.watch::<Changed>(&()).await.unwrap();
    story.bluez.release_name("org.bluez").await.unwrap();
    told.until(|it| it.seen == Seen::Away).await.unwrap();
    let now = ask::<GetSnapshot>(&mut story.caller, &()).await;
    assert_eq!(now.seen, Seen::Away);

    let away = Refused::Said(Trouble::BluezAway);
    let on = SetPowered {
        adapter_key: None,
        powered: true,
    };
    let answer_to = answer::<Power>(&mut story.caller, &on).await;
    assert_eq!(answer_to.unwrap_err(), away);
    let pairable = AdapterOperationParams {
        key: study,
        operation: AdapterOperation::SetPairable(true),
    };
    let answer_to = answer::<OperateAdapter>(&mut story.caller, &pairable).await;
    assert_eq!(answer_to.unwrap_err(), away);
    let nothing = ManagementChange::default();
    let answer_to = answer::<UpdateManagement>(&mut story.caller, &nothing).await;
    assert_eq!(answer_to.unwrap_err(), away);
    let nothing = DevicePolicyUpdate {
        key: lantern.clone(),
        changes: DevicePolicyChange::default(),
    };
    let answer_to = answer::<UpdateDevicePolicy>(&mut story.caller, &nothing).await;
    assert_eq!(answer_to.unwrap_err(), away);
    let search = params::StartScan::default();
    let answer_to = answer::<StartScan>(&mut story.caller, &search).await;
    let no_scan = Refused::Said(NoScan::Said(Trouble::BluezAway));
    assert_eq!(answer_to.unwrap_err(), no_scan);
    let star = story.home.join("star.txt");
    std::fs::write(&star, "twinkle").unwrap();
    let file = params::SendFile {
        device_key: lantern.clone(),
        path: star.to_str().unwrap().into(),
    };
    let answer_to = answer::<SendFile>(&mut story.caller, &file).await;
    let not_sent = Refused::Said(NotSent::Said(Trouble::BluezAway));
    assert_eq!(answer_to.unwrap_err(), not_sent);

    let connect = DeviceOperationParams {
        key: lantern,
        operation: DeviceOperation::CONNECT,
    };
    let mut asked = story.caller.ask::<OperateDevice>(&connect).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let over = |it: &Operation| it.stage.is_over();
    let last = asked.then().until(over).await.unwrap();
    assert_eq!(last.stage, Stage::Failed(Fault::Said(Trouble::BluezAway)));
}

/// With the signal of systemd.
#[tokio::test]
async fn when_the_daemon_ends_everybody_is_told() {
    let mut story = Story::begins().await;
    let connect = DeviceOperationParams {
        key: story.device(LANTERN).await,
        operation: DeviceOperation::CONNECT,
    };
    story.connects(Connects::Never);
    let mut other = story.other().await;
    let mut told = other.watch::<Changed>(&()).await.unwrap();
    told.state().await.unwrap();
    let mut asked = story.caller.ask::<OperateDevice>(&connect).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let mut steps = asked.then();
    let connects = |it: &Operation| it.stage == Stage::Connecting;
    steps.until(connects).await.unwrap();
    // A change is under way too, and BlueZ does not answer.
    story.radio.held.hold("Alias");
    let rename = AdapterOperationParams {
        key: story.adapter(STUDY).await,
        operation: AdapterOperation::SetAlias("Loft".into()),
    };
    let mut change = story.caller.ask::<OperateAdapter>(&rename).await.unwrap();
    story.is_held("Alias").await;

    kill_process(Pid::from_child(&story.daemon.0), Signal::TERM).unwrap();
    assert_eq!(told.end().await.unwrap(), Ended::Closing);
    assert_eq!(steps.end().await.unwrap(), Ended::Closing);
    let answer = change.answer().await.unwrap();
    assert_eq!(answer, Err(Refused::Unknown(Unknown::Unconfirmed)));
    until("the end of the daemon", async || {
        let ended = story.daemon.0.try_wait().unwrap();
        ended.inspect(|status| assert!(status.success())).is_some()
    })
    .await;
    assert!(!story.home.join("bt-daemon.sock").exists());
}

/// A command for people: text, and no addresses.
#[tokio::test]
async fn the_probe_of_bluez_prints_what_there_is() {
    let story = Story::begins().await;
    let mut probe = program(&story.bus, &story.home, "probe-bluez");
    probe.stdout(std::process::Stdio::piped());
    // BlueZ is made up on this thread.
    let probe = tokio::task::spawn_blocking(move || probe.output());
    let probe = timeout(Duration::from_secs(20), probe).await.unwrap();
    let probe = probe.unwrap().unwrap();
    assert!(probe.status.success());
    let text = String::from_utf8(probe.stdout).unwrap();
    assert!(text.contains("Adapter Study: on\n"), "{text}");
    assert!(text.contains("  Paper Lantern: paired"), "{text}");
    assert!(!text.contains("02:00"), "{text}");
}

/// As many devices as nobody has, and as many operations as are remembered: each says what
/// became of it, and not all over again what the devices are.
#[tokio::test]
async fn the_list_of_all_that_is_under_way_fits() {
    let mut story = Story::begins().await;
    bluez::many(&story.bluez, &story.radio).await;
    story.until_state(|it| it.devices.len() >= 200).await;
    let now = story.state().await;
    let paired = now.devices.iter().filter(|it| it.state.paired);
    let keys: Vec<_> = paired.map(|it| it.key.clone()).collect();
    for keys in keys[..bt_api::MAX_ENDED_OPERATIONS].chunks(8) {
        let mut all = Vec::new();
        for key in keys {
            let trust = DeviceOperationParams {
                key: key.clone(),
                operation: DeviceOperation::SetTrusted(true),
            };
            let mut asked = story.caller.ask::<OperateDevice>(&trust).await.unwrap();
            asked.answer().await.unwrap().unwrap();
            all.push(asked);
        }
        for asked in all {
            let over = |it: &Operation| it.stage.is_over();
            let last = asked.then().until(over).await.unwrap();
            assert!(last.snapshot.is_some(), "{last:?}");
        }
    }
    let all = ask::<GetRequests>(&mut story.caller, &()).await.operations;
    assert_eq!(all.recent.len(), bt_api::MAX_ENDED_OPERATIONS);
    assert!(all.recent.iter().all(|it| it.stage == Stage::Completed));
    assert!(all.recent.iter().all(|it| it.snapshot.is_none()));

    // The same for searches.
    for _ in 0..MOST_SEARCHES_OF_ONE {
        let minute = params::StartScan {
            timeout_ms: 60_000,
            ..params::StartScan::default()
        };
        ask::<StartScan>(&mut story.caller, &minute).await;
    }
    let stopped = ask::<StopScan>(&mut story.caller, &params::StopScan::default()).await;
    assert_eq!(stopped.scans.len(), MOST_SEARCHES_OF_ONE);
    assert!(stopped.after.unwrap().devices.len() >= 200);
}

/// What is kept of a caller's words is no longer than what the daemon itself would say.
#[tokio::test]
async fn a_key_or_a_name_that_is_too_long_is_not_kept() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let long = "k".repeat(900_000);
    let profile = DevicePolicyUpdate {
        key: lantern.clone(),
        changes: DevicePolicyChange {
            preferred_audio_profile_key: Some(Some(long.clone())),
            ..DevicePolicyChange::default()
        },
    };
    let too_long = |field, least, most| Refused::Invalid {
        field,
        rule: Rule::Length { least, most },
    };
    let answer_to = answer::<UpdateDevicePolicy>(&mut story.caller, &profile).await;
    let field = field_name!("changes.preferred_audio_profile_key");
    assert_eq!(answer_to.unwrap_err(), too_long(field, 1, 128));
    let preferred = ManagementChange {
        preferred_adapter_key: Some(long.clone()),
        ..ManagementChange::default()
    };
    let answer_to = answer::<UpdateManagement>(&mut story.caller, &preferred).await;
    let field = field_name!("preferred_adapter_key");
    assert_eq!(answer_to.unwrap_err(), too_long(field, 0, 128));
    for (alias, rule) in [
        (
            "é".repeat(125),
            Rule::Length {
                least: 1,
                most: 248,
            },
        ),
        ("Lan\0tern".into(), Rule::Form),
    ] {
        let name = DeviceOperationParams {
            key: lantern.clone(),
            operation: DeviceOperation::SetAlias(alias.clone()),
        };
        let answer_to = answer::<OperateDevice>(&mut story.caller, &name).await;
        let field = field_name!("operation.alias");
        let wrong = Refused::Invalid { field, rule };
        assert_eq!(answer_to.unwrap_err(), wrong.clone());
        let name = AdapterOperationParams {
            key: story.adapter(STUDY).await,
            operation: AdapterOperation::SetAlias(alias),
        };
        let answer_to = answer::<OperateAdapter>(&mut story.caller, &name).await;
        assert_eq!(
            format!("{:?}", answer_to.unwrap_err()),
            format!("{wrong:?}")
        );
    }
}
