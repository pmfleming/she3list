//! The adapters and the policies: what is set, and what is refused.
use bt_api::{
    bluetooth::{
        Changed, OperateAdapter, Outcome, OutcomeState, Power, UpdateAdapter, UpdateDevicePolicy,
        UpdateManagement,
    },
    model::{AudioRoute, DevicePolicy, LaunchState, ManagementPolicy, Seen, Snapshot},
    params::{
        AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate,
        DevicePolicyChange, DevicePolicyUpdate, ManagementChange, SetPowered,
    },
    refusals::{Fault, Trouble},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Refused, Rule},
};

use super::{ATTIC, LANTERN, NOBODY, STUDY, Story, adapter, answer, ask, device, until};

const NOT_THERE: Refused<Trouble> = Refused::Said(Trouble::NotThere);

#[tokio::test]
async fn the_power_of_one_adapter_or_of_all() {
    let mut story = Story::begins().await;
    let attic = story.adapter(ATTIC).await;
    let mut watched = story.caller.watch::<Changed>(&()).await.unwrap();
    let first = watched.state().await.unwrap();
    for (key, powered) in [
        (Some(attic.clone()), true),
        (Some(attic), false),
        (None, true),
        (None, false),
    ] {
        let all = key.is_none();
        let params = SetPowered {
            adapter_key: key,
            powered,
        };
        let after = ask::<Power>(&mut story.caller, &params).await.unwrap();
        assert_eq!(adapter(&after, ATTIC).powered, powered);
        assert_eq!(adapter(&after, STUDY).powered, powered || !all);
        // Whoever watches hears of it too, and the numbers only grow.
        let told = watched.until(|it| match &it.seen {
            Seen::There(now) => adapter(now, ATTIC).powered == powered,
            _ => false,
        });
        assert!(told.await.unwrap().revision > first.revision);
    }
    for (key, refused) in [
        ("adapter-nobody", NOT_THERE),
        (
            "",
            Refused::Invalid {
                field: field_name!("adapter_key"),
                rule: Rule::Empty,
            },
        ),
    ] {
        let params = SetPowered {
            adapter_key: Some(key.into()),
            powered: true,
        };
        let answer = answer::<Power>(&mut story.caller, &params).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
}

#[tokio::test]
async fn every_setting_of_an_adapter() {
    let mut story = Story::begins().await;
    let study = story.adapter(STUDY).await;
    let set = |key: &str, operation| AdapterOperationParams {
        key: key.into(),
        operation,
    };
    let mut after = None;
    for operation in [
        AdapterOperation::SetAlias("Study \"é\"".into()),
        AdapterOperation::SetDiscoverable(true),
        AdapterOperation::SetPairable(false),
        AdapterOperation::SetDiscoverableTimeout(u32::MAX),
        AdapterOperation::SetPairableTimeout(7),
    ] {
        after = ask::<OperateAdapter>(&mut story.caller, &set(&study, operation)).await;
    }
    let after = after.unwrap();
    let now = adapter(&after, STUDY);
    assert_eq!(now.alias, "Study \"é\"");
    assert!(now.discoverable && !now.pairable);
    assert_eq!(
        (now.discoverable_timeout, now.pairable_timeout),
        (u32::MAX, 7)
    );

    for (key, operation, refused) in [
        (
            "adapter-nobody",
            AdapterOperation::SetPairable(true),
            NOT_THERE,
        ),
        (
            &*study,
            AdapterOperation::SetAlias(String::new()),
            Refused::Invalid {
                field: field_name!("operation.alias"),
                rule: Rule::Empty,
            },
        ),
        (
            "",
            AdapterOperation::SetPairable(true),
            Refused::Invalid {
                field: field_name!("key"),
                rule: Rule::Empty,
            },
        ),
    ] {
        let answer = answer::<OperateAdapter>(&mut story.caller, &set(key, operation)).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
    // An error of the bus, and none of BlueZ.
    let thirteen = set(&study, AdapterOperation::SetDiscoverableTimeout(13));
    let answer = answer::<OperateAdapter>(&mut story.caller, &thirteen).await;
    assert_eq!(answer.unwrap_err(), Refused::Said(Trouble::BluezAway));
}

#[tokio::test]
async fn several_settings_at_once_end_at_the_first_that_fails() {
    let mut story = Story::begins().await;
    let study = story.adapter(STUDY).await;
    let update = |key: &str, seconds| AdapterUpdate {
        key: key.into(),
        changes: AdapterChanges {
            alias: Some("Loft".into()),
            discoverable_timeout: Some(seconds),
            pairable_timeout: Some(0),
        },
    };
    let settings = |seconds| {
        [
            AdapterOperation::SetAlias("Loft".into()),
            AdapterOperation::SetDiscoverableTimeout(seconds),
            AdapterOperation::SetPairableTimeout(0),
        ]
    };
    let became =
        |outcomes: &[Outcome]| -> Vec<_> { outcomes.iter().map(|it| it.setting.clone()).collect() };
    let done = ask::<UpdateAdapter>(&mut story.caller, &update(&study, 120)).await;
    assert_eq!(became(&done.outcomes), settings(120));
    let applied = |it: &Outcome| it.state == OutcomeState::Applied;
    assert!(done.outcomes.iter().all(applied), "{done:?}");
    let after = done.after.unwrap();
    assert_eq!(adapter(&after, STUDY).alias, "Loft");
    assert_eq!(adapter(&after, STUDY).discoverable_timeout, 120);

    let half = ask::<UpdateAdapter>(&mut story.caller, &update(&study, 13)).await;
    assert_eq!(became(&half.outcomes), settings(13));
    let [alias, discoverable, pairable] = &half.outcomes[..] else {
        panic!("{half:?}");
    };
    assert_eq!(alias.state, OutcomeState::Applied);
    let unknown = OutcomeState::Unknown(Fault::Said(Trouble::BluezAway));
    assert_eq!(discoverable.state, unknown);
    assert_eq!(pairable.state, OutcomeState::NotAttempted);
    let after = half.after.unwrap();
    assert_eq!(adapter(&after, STUDY).discoverable_timeout, 120);

    let nobody = ask::<UpdateAdapter>(&mut story.caller, &update("adapter-nobody", 1)).await;
    let states: Vec<_> = nobody.outcomes.iter().map(|it| it.state).collect();
    let not_there = OutcomeState::Unknown(Fault::Said(Trouble::NotThere));
    let not_attempted = OutcomeState::NotAttempted;
    assert_eq!(states, [not_there, not_attempted, not_attempted]);

    // What is wrong is refused before anything is written.
    let mut nothing = update(&study, 1);
    nothing.changes = AdapterChanges::default();
    let mut nameless = update(&study, 1);
    nameless.changes.alias = Some(String::new());
    for (wrong, field) in [
        (update("", 1), field_name!("key")),
        (nothing, field_name!("changes")),
        (nameless, field_name!("changes.alias")),
    ] {
        let rule = Rule::Empty;
        let answer = answer::<UpdateAdapter>(&mut story.caller, &wrong).await;
        assert_eq!(answer.unwrap_err(), Refused::Invalid { field, rule });
    }
    let still = |it: &Snapshot| adapter(it, STUDY).discoverable_timeout == 120;
    story.until_state(still).await;
}

#[tokio::test]
async fn the_policies_are_kept_and_what_is_left_out_stays() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let change = ManagementChange {
        launch_state: Some(LaunchState::Enable),
        reconnect_on_resume: Some(false),
        trust_after_pair: Some(false),
        preferred_adapter_key: Some("adapter-\"é\"".into()),
        show_blocked_devices: Some(true),
        show_recent_devices: Some(true),
    };
    let after = ask::<UpdateManagement>(&mut story.caller, &change).await;
    let everything = ManagementPolicy {
        version: ManagementPolicy::VERSION,
        launch_state: LaunchState::Enable,
        reconnect_on_resume: false,
        trust_after_pair: false,
        preferred_adapter_key: "adapter-\"é\"".into(),
        show_blocked_devices: true,
        show_recent_devices: true,
    };
    assert_eq!(after.unwrap().management, everything);
    let nothing = ManagementChange::default();
    let after = ask::<UpdateManagement>(&mut story.caller, &nothing).await;
    assert_eq!(after.unwrap().management, everything);

    let update = |key: &str, changes| DevicePolicyUpdate {
        key: key.into(),
        changes,
    };
    let of_its_own = DevicePolicyChange {
        reconnect_on_resume: Some(Some(true)),
        trust_after_pair: Some(Some(true)),
        power_on_connect: Some(Some(false)),
        wait_for_services: Some(Some(false)),
        fast_pair_controls_enabled: Some(Some(false)),
        audio_route_on_connect: Some(Some(AudioRoute::Switch)),
        preferred_audio_profile_key: Some(Some("audio-profile-\"é\"".into())),
    };
    let set = update(&lantern, of_its_own);
    let after = ask::<UpdateDevicePolicy>(&mut story.caller, &set).await;
    let policy = DevicePolicy {
        reconnect_on_resume: true,
        trust_after_pair: true,
        power_on_connect: false,
        wait_for_services: false,
        fast_pair_controls_enabled: false,
        audio_route_on_connect: AudioRoute::Switch,
        preferred_audio_profile_key: Some("audio-profile-\"é\"".into()),
    };
    assert_eq!(device(&after.unwrap(), LANTERN).policy, policy);

    // Another daemon finds them, and a change with nothing in it leaves them as they are.
    // The key of the device is written a moment after the policy.
    let keys = story.home.join("state/device-identities.json");
    until("the key of the device on the disk", async || {
        std::fs::read_to_string(&keys).is_ok_and(|keys| keys.contains(&lantern))
    })
    .await;
    story.begins_again().await;
    assert_eq!(story.state().await.management, everything);
    let same = update(&lantern, DevicePolicyChange::default());
    let after = ask::<UpdateDevicePolicy>(&mut story.caller, &same).await;
    assert_eq!(device(&after.unwrap(), LANTERN).policy, policy);

    // Without its own settings a device has the global ones, and the defaults.
    let cleared = DevicePolicyChange {
        reconnect_on_resume: Some(None),
        trust_after_pair: Some(None),
        power_on_connect: Some(None),
        wait_for_services: Some(None),
        fast_pair_controls_enabled: Some(None),
        audio_route_on_connect: Some(None),
        preferred_audio_profile_key: Some(None),
    };
    let after = ask::<UpdateDevicePolicy>(&mut story.caller, &update(&lantern, cleared)).await;
    let after = after.unwrap();
    let policy = &device(&after, LANTERN).policy;
    assert!(!policy.reconnect_on_resume && !policy.trust_after_pair);
    assert!(policy.power_on_connect && policy.wait_for_services);
    assert_eq!(policy.audio_route_on_connect, AudioRoute::Keep);
    assert_eq!(policy.preferred_audio_profile_key, None);

    let no_profile = DevicePolicyChange {
        preferred_audio_profile_key: Some(Some(String::new())),
        ..DevicePolicyChange::default()
    };
    for (wrong, refused) in [
        (update(NOBODY, DevicePolicyChange::default()), NOT_THERE),
        (
            update(&lantern, no_profile),
            Refused::Invalid {
                field: field_name!("changes.preferred_audio_profile_key"),
                rule: Rule::Empty,
            },
        ),
    ] {
        let answer = answer::<UpdateDevicePolicy>(&mut story.caller, &wrong).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
}
