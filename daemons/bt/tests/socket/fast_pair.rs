//! Fast Pair and the keyring: pairing waits for it, and a key that is in there is not left
//! behind without a word.
use std::time::Duration;

use bt_api::{
    bluetooth::{CancelOperation, OpenKeyring, OperateDevice, UpdateDevicePolicy},
    model::{Keyring, ManagementPolicy, Provisioning, Snapshot},
    params::{
        DeviceOperation, DeviceOperationParams, DevicePolicyChange, DevicePolicyUpdate,
        RequestParams,
    },
    refusals::{Fault, NotOpened, Trouble},
    requests::{Operation, Stage},
};
use rustix::process::{Pid, Signal, kill_process};
use shelllist_daemon_core::socket::{Ended, Refused, Unknown};

use super::{
    BELL, Caller, KEYBOARD, LANTERN, Story, adapter, answer, ask, bluez, device,
    keyring::{Owner, Store},
    until,
};

/// The base point of the curve: a public key that is right, and nobody's.
pub const PUBLIC_KEY: &str = "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296\
                              4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";
pub const SCHEMA: (&str, &str) = (
    "xdg:schema",
    "org.laufan.BluetoothDaemon.FastPairAccountKey",
);

pub async fn ends(caller: &mut Caller, key: &str, operation: DeviceOperation) -> Operation {
    let params = DeviceOperationParams {
        key: key.into(),
        operation,
    };
    let mut asked = caller.ask::<OperateDevice>(&params).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let over = |it: &Operation| it.stage.is_over();
    asked.then().until(over).await.unwrap()
}

#[tokio::test]
async fn the_key_of_a_new_device_waits_for_the_keyring() {
    let mut story = Story::begins().await;
    let keyboard = story.finds(KEYBOARD).await;
    assert_eq!(story.state().await.keyring, Keyring::Away);
    let paired = ends(&mut story.caller, &keyboard, DeviceOperation::PAIR).await;
    assert_eq!(paired.stage, Stage::Completed);

    let provision = DeviceOperationParams {
        key: keyboard.clone(),
        operation: DeviceOperation::ProvisionFastPair {
            anti_spoofing_public_key: Some(PUBLIC_KEY.into()),
        },
    };
    let mut asked = story.caller.ask::<OperateDevice>(&provision).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let mut told = asked.then();
    let waits = |it: &Operation| it.stage == Stage::WaitingForKeyring;
    let waiting = told.until(waits).await.unwrap();

    // There is one, and it is locked. Everybody is told, and the work still waits.
    let store = Store::default();
    store.kept().locked = true;
    let keyring = store.serve(story.bus.builder()).await;
    // So that whoever shows it knows when to offer the window.
    story
        .until_state(|it| it.keyring == Keyring::Locked && it.keys_waiting == 1)
        .await;
    let waiting = told
        .until(|it| it.revision > waiting.revision)
        .await
        .unwrap();
    assert_eq!(waiting.stage, Stage::WaitingForKeyring);

    store.lock(&keyring, false).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let goes_on = told.until(|it| it.stage != Stage::WaitingForKeyring).await;
    assert_eq!(goes_on.unwrap().stage, Stage::Running);
    // The keyboard never says which model it is, and so it gets no key.
    let last = told.until(|it| it.stage.is_over()).await.unwrap();
    assert!(matches!(last.stage, Stage::Failed(_)), "{last:?}");
    assert_eq!(told.end().await.unwrap(), Ended::Finished);
    assert_eq!(store.done("CreateItem"), 0);
    story.until_state(|it| it.keys_waiting == 0).await;
    // Nobody had asked for a window.
    assert_eq!((store.done("Unlock"), store.done("Prompt")), (0, 0));
    assert!(
        !story
            .home
            .join("state/fast-pair-account-keys.json")
            .exists()
    );
}

/// Only when a person asks for it does the keyring show its window. The daemon says what came of
/// that, and not before.
#[tokio::test]
async fn a_person_has_the_keyring_opened() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let refused = |why| Err(Refused::Said(why));
    let away = answer::<OpenKeyring>(&mut story.caller, &()).await;
    assert_eq!(away, refused(NotOpened::Away));

    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    store.kept().locked = true;
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    assert_eq!((store.done("Unlock"), store.done("Prompt")), (0, 0));
    // No device waits, and it can be opened all the same.
    assert_eq!(story.state().await.keys_waiting, 0);

    store.kept().owner = Owner::ClosesTheWindow;
    let closed = answer::<OpenKeyring>(&mut story.caller, &()).await;
    assert_eq!(closed, refused(NotOpened::Dismissed));
    assert_eq!(story.state().await.keyring, Keyring::Locked);
    store.kept().owner = Owner::TypesThePassword;
    ask::<OpenKeyring>(&mut story.caller, &()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    assert_eq!((store.done("Prompt"), store.done("Dismiss")), (2, 0));
    // It is open, and needs no window.
    ask::<OpenKeyring>(&mut story.caller, &()).await;
    assert_eq!(store.done("Prompt"), 2);

    // It goes away while its window is there.
    store.kept().owner = Owner::IsAway;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let mut asked = story.caller.ask::<OpenKeyring>(&()).await.unwrap();
    until("the window", async || store.done("Prompt") == 3).await;
    keyring.close().await.unwrap();
    assert_eq!(asked.answer().await.unwrap(), refused(NotOpened::Away));
}

/// It is there for a while, and holds up nobody: two wait for the same one, everybody else goes
/// on, and if the keyring is opened in another way, it goes.
#[tokio::test]
async fn a_window_that_nobody_answers_holds_up_nobody() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.kept().locked = true;
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let mut other = story.other().await;
    let mut one = story.caller.ask::<OpenKeyring>(&()).await.unwrap();
    until("the window", async || store.done("Prompt") == 1).await;
    let mut two = other.ask::<OpenKeyring>(&()).await.unwrap();
    let trusts = ends(
        &mut story.caller,
        &lantern,
        DeviceOperation::SetTrusted(true),
    )
    .await;
    assert_eq!(trusts.stage, Stage::Completed);
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);

    store.lock(&keyring, false).await;
    assert_eq!(one.answer().await.unwrap(), Ok(()));
    assert_eq!(two.answer().await.unwrap(), Ok(()));
    assert_eq!((store.done("Prompt"), store.done("Dismiss")), (1, 1));

    // The end of the daemon does not wait for a person.
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let mut asked = story.caller.ask::<OpenKeyring>(&()).await.unwrap();
    until("the window", async || store.done("Prompt") == 2).await;
    kill_process(Pid::from_child(&story.daemon.0), Signal::TERM).unwrap();
    let unconfirmed = Err(Refused::Unknown(Unknown::Unconfirmed));
    assert_eq!(asked.answer().await.unwrap(), unconfirmed);
    until("the window is gone", async || store.done("Dismiss") == 2).await;
}

/// Another keyring takes its place while the window is there, or before it comes. The window was
/// not closed by anybody.
#[tokio::test]
async fn a_keyring_that_is_another_one_now_was_away() {
    let mut story = Story::begins().await;
    let store = Store::default();
    store.kept().locked = true;
    let first = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let away = Err(Refused::Said(NotOpened::Away));

    let mut asked = story.caller.ask::<OpenKeyring>(&()).await.unwrap();
    until("the window", async || store.done("Prompt") == 1).await;
    let _second = store.serve(story.bus.builder()).await;
    first.close().await.unwrap();
    assert_eq!(asked.answer().await.unwrap(), away);

    store.kept().goes = true;
    let mut asked = story.caller.ask::<OpenKeyring>(&()).await.unwrap();
    until("the next one", async || store.done("Unlock") == 2).await;
    let _third = store.serve(story.bus.builder()).await;
    assert_eq!(asked.answer().await.unwrap(), away);
    assert_eq!(story.state().await.keyring, Keyring::Locked);
}

/// Several keys of a device, or one that is locked by itself: the device is given none, and why is
/// said.
#[tokio::test]
async fn a_key_that_is_in_the_way_has_its_word() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    store.lock_only("device", &lantern, true);
    for why in [Trouble::KeyLocked, Trouble::SeveralKeys] {
        let keyring = store.serve(story.bus.builder()).await;
        story.until_state(|it| it.keyring == Keyring::Open).await;
        let provision = DeviceOperation::ProvisionFastPair {
            anti_spoofing_public_key: Some(PUBLIC_KEY.into()),
        };
        let refused = ends(&mut story.caller, &lantern, provision).await;
        assert_eq!(refused.stage, Stage::Failed(Fault::Said(why)));
        let another = [SCHEMA, ("device", &lantern), ("more", "of it")];
        store.put(&another, &[4; 16]);
        keyring.close().await.unwrap();
        story.until_state(|it| it.keyring == Keyring::Away).await;
    }
}

pub fn is_there(it: &Snapshot, key: &str) -> bool {
    let mut devices = it.devices.iter();
    devices.any(|it| it.key == key && it.state.paired)
}

/// BlueZ does not have it any more, and the daemon says what it still has of it.
pub fn is_left_over(it: &Snapshot, key: &str) -> bool {
    it.left_over.iter().any(|it| it.key == key)
}

#[tokio::test]
async fn a_device_and_its_key_go_together() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    store.put(&[SCHEMA, ("device", "device-of-before")], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(!is_there(&removed.snapshot.unwrap(), &lantern));
    assert!(store.secrets("device", &lantern).is_empty());
    assert_eq!(store.secrets("device", "device-of-before").len(), 1);
}

/// Nothing has changed then, and nothing is remembered for later. A person opens the keyring and
/// tries again. A device without a key does not wait for that.
#[tokio::test]
async fn a_device_whose_key_cannot_be_deleted_stays() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    ends(&mut story.caller, &lantern, DeviceOperation::CONNECT).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    store.kept().locked = true;
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let locked = Stage::Failed(Fault::Said(Trouble::KeyringLocked));
    assert_eq!(refused.stage, locked);
    let now = story.state().await;
    assert!(is_there(&now, &lantern) && device(&now, LANTERN).state.connected);
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    let removed = ends(&mut story.caller, &bell, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);

    store.kept().owner = Owner::TypesThePassword;
    ask::<OpenKeyring>(&mut story.caller, &()).await;
    assert!(is_there(&*story.state().await, &lantern));
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(store.secrets("device", &lantern).is_empty());
}

/// Nobody can ask, and the daemon still knows who has a key. So does the next one.
#[tokio::test]
async fn without_a_keyring_only_a_device_without_a_key_can_go() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let known = story.home.join("state/known-devices.json");
    until("it is on the disk", async || {
        let known = std::fs::read_to_string(&known).unwrap_or_default();
        known.contains("with_account_key")
    })
    .await;
    keyring.close().await.unwrap();
    story.begins_again().await;
    let away = Stage::Failed(Fault::Said(Trouble::KeyringAway));
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(refused.stage, away);
    assert!(is_there(&*story.state().await, &lantern));
    let removed = ends(&mut story.caller, &bell, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);

    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(store.secrets("device", &lantern).is_empty());
}

/// The key is gone, and then BlueZ does not remove the device, or the removal is given up. The
/// device is the same as before and without a key. It can be removed later, whatever the keyring
/// does.
#[tokio::test]
async fn a_device_can_be_left_without_its_key() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    ends(&mut story.caller, &lantern, DeviceOperation::CONNECT).await;
    let store = Store::default();
    let held = story.radio.held.clone();
    for gives_up in [true, false] {
        store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
        let keyring = store.serve(story.bus.builder()).await;
        story.until_state(|it| it.keyring == Keyring::Open).await;
        if gives_up {
            held.hold("before Disconnect");
            let remove = DeviceOperationParams {
                key: lantern.clone(),
                operation: DeviceOperation::Remove,
            };
            let mut asked = story.caller.ask::<OperateDevice>(&remove).await.unwrap();
            let request_id = asked.answer().await.unwrap().unwrap().request_id;
            story.is_held("before Disconnect").await;
            let which = RequestParams { request_id };
            let ended = ask::<CancelOperation>(&mut story.caller, &which).await;
            assert_eq!(ended.stage, Stage::Cancelled);
            held.answer("before Disconnect");
        } else {
            held.refuse("RemoveDevice");
            let failed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
            assert!(matches!(failed.stage, Stage::Failed(Fault::Failed { .. })));
        }
        assert!(store.secrets("device", &lantern).is_empty());
        assert!(is_there(&*story.state().await, &lantern));
        // It has none, and would have to be paired again for one.
        let provision = DeviceOperation::ProvisionFastPair {
            anti_spoofing_public_key: Some(PUBLIC_KEY.into()),
        };
        let refused = ends(&mut story.caller, &lantern, provision).await;
        let said = Stage::Failed(Fault::Said(Trouble::NotJustPaired));
        assert_eq!(refused.stage, said);
        keyring.close().await.unwrap();
        story.until_state(|it| it.keyring == Keyring::Away).await;
    }
    held.refuse_nothing();
    store.kept().locked = true;
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(!is_there(&removed.snapshot.unwrap(), &lantern));
}

/// A device with a key has the word for it, and needs no other one.
#[tokio::test]
async fn a_key_from_before_is_found_in_the_keyring() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let provision = DeviceOperation::ProvisionFastPair {
        anti_spoofing_public_key: Some(PUBLIC_KEY.into()),
    };
    let refused = ends(&mut story.caller, &lantern, provision).await;
    let said = Stage::Failed(Fault::Said(Trouble::HasKey));
    assert_eq!(refused.stage, said);
    let now = story.state().await;
    if let Some(features) = &device(&now, LANTERN).presentation.fast_pair {
        assert_eq!(features.provisioning, Provisioning::Done);
    }

    // The keyring is started again, and the key is found again, in a session of its own.
    keyring.close().await.unwrap();
    story.until_state(|it| it.keyring == Keyring::Away).await;
    let opened = store.done("OpenSession");
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    assert_eq!(store.done("OpenSession"), opened + 1);
    let provision = DeviceOperation::ProvisionFastPair {
        anti_spoofing_public_key: Some(PUBLIC_KEY.into()),
    };
    let refused = ends(&mut story.caller, &lantern, provision).await;
    assert_eq!(refused.stage, said);
}

impl Story {
    /// Somebody removes the device with another program.
    pub async fn another_hand_removes(&self, adapter: &str, last: &str) {
        let server = self.bluez.object_server();
        let path = bluez::device(adapter, last);
        // The path can stay for something else that is there.
        server.remove::<bluez::Device, _>(path).await.unwrap();
    }

    pub fn knows_on_the_disk(&self, text: &str) -> bool {
        let known = self.home.join("state/known-devices.json");
        std::fs::read_to_string(known)
            .unwrap_or_default()
            .contains(text)
    }
}

/// A keyring that is there and does not answer is as good as none. The device and its key stay,
/// and both go when it answers again.
#[tokio::test]
async fn a_slow_keyring_is_told_as_one_that_is_away() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.kept().slow = Duration::from_secs(7);
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let away = Stage::Failed(Fault::Said(Trouble::KeyringAway));
    assert_eq!(refused.stage, away);
    story.until_state(|it| it.keyring == Keyring::Away).await;
    let now = story.state().await;
    assert!(is_there(&now, &lantern));
    assert_eq!(store.secrets("device", &lantern).len(), 1);

    store.kept().slow = Duration::ZERO;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(store.secrets("device", &lantern).is_empty());
}

/// That a device has no key is known from an open keyring. That a locked one finds nothing is no
/// proof: some find nothing at all then.
#[tokio::test]
async fn a_locked_keyring_that_finds_nothing_proves_nothing() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.kept().blind = true;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let locked = Stage::Failed(Fault::Said(Trouble::KeyringLocked));
    assert_eq!(refused.stage, locked);
    let removed = ends(&mut story.caller, &bell, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
}

/// What the old daemon had is stranded, its settings too: this one reads none of it and changes
/// none of it, whatever it says. Its files are in the same folder.
#[tokio::test]
async fn nothing_is_taken_over_from_the_old_daemon() {
    let mut story = Story::begins().await;
    // Made of the address, and so the same with the old daemon.
    let study = story.adapter(super::STUDY).await;
    story.stops();
    let state = story.home.join("state");
    // It may not have written anything yet.
    let _ = std::fs::remove_dir_all(&state);
    std::fs::create_dir(&state).unwrap();
    let mut old = [
        (
            "device-identities.json",
            r#"{"version":1,
                "adapters":{"hci0":"02:00:00:00:00:A0"},
                "devices":{"02:00:00:00:00:A0:02:00:00:00:00:01":"device-old-lantern",
                           "02:00:00:00:00:A0:02:00:00:00:00:07":"device-old-gone"},
                "presentations":{"device-old-lantern":{"icon":"audio-headset"}}}"#
                .to_owned(),
        ),
        (
            "device-policy.json",
            r#"{"version":1,"devices":{"device-old-lantern":{"reconnect_on_resume":false}}}"#
                .into(),
        ),
        (
            "management-policy.json",
            r#"{"version":1,"launch_state":"disable","reconnect_on_resume":false,
                "trust_after_pair":false,"preferred_adapter_key":"STUDY",
                "show_blocked_devices":true,"show_recent_devices":true}"#
                .replace("STUDY", &study),
        ),
        (
            "runtime-state.json",
            r#"{"version":1,"adapter_power":{"STUDY":false},
                "connected_device_keys":["device-old-lantern"]}"#
                .replace("STUDY", &study),
        ),
    ];
    for (name, text) in &old {
        std::fs::write(state.join(name), text).unwrap();
    }
    let store = Store::default();
    store.put(&[SCHEMA, ("device", "device-old-lantern")], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.begins_again().await;
    let now = story.until_state(|it| it.keyring == Keyring::Open).await;
    // It has learned from BlueZ which devices there are, and knows of no other one.
    assert!(now.left_over.is_empty(), "{:?}", now.left_over);
    let lantern = device(&now, LANTERN);
    assert!(lantern.state.paired && lantern.policy.reconnect_on_resume);
    assert_ne!(lantern.key, "device-old-lantern");
    // And it has the settings that it has without any.
    assert_eq!(now.management, ManagementPolicy::default());
    assert!(adapter(&now, super::STUDY).powered);
    story.has_a_policy(&lantern.key).await;
    until("it is on the disk", async || {
        story.knows_on_the_disk(&lantern.key)
    })
    .await;
    let removed = ends(&mut story.caller, &lantern.key, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    // The address of one that only the old daemon knew.
    assert!(!story.knows_on_the_disk("02:00:00:00:00:07"));
    for (name, text) in &old {
        let left = std::fs::read_to_string(state.join(name)).unwrap();
        assert_eq!(&left, text, "{name}");
    }
    assert_eq!(store.secrets("device", "device-old-lantern").len(), 1);

    // No file of then can keep the daemon from starting.
    for (name, text) in &mut old {
        "torn".clone_into(text);
        std::fs::write(state.join(name), text).unwrap();
    }
    story.begins_again().await;
}

/// Somebody has paired it with another program, and the daemon sees it for the first time. It
/// gets an opaque key that is new, and no keyring can have anything for that. So it has no account
/// key, and that is known without asking.
#[tokio::test]
async fn a_device_that_is_met_for_the_first_time_can_go_whatever_the_keyring_does() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed, "no keyring at all");
    let store = Store::default();
    for (seen, set) in [
        (Keyring::Away, [true, false, false]),
        (Keyring::Locked, [false, true, false]),
        (Keyring::Locked, [false, true, true]),
        (Keyring::Open, [false, false, false]),
    ] {
        {
            let mut kept = store.kept();
            [kept.silent, kept.locked, kept.blind] = set;
        }
        let keyring = store.serve(story.bus.builder()).await;
        story.until_state(|it| it.keyring == seen).await;
        bluez::lantern_comes(&story.bluez, &story.radio).await;
        let there = |it: &Snapshot| {
            it.devices
                .iter()
                .any(|it| it.identity.address.ends_with(":01"))
        };
        story.until_state(there).await;
        let lantern = story.device(LANTERN).await;
        let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
        assert_eq!(removed.stage, Stage::Completed, "{seen:?} {set:?}");
        keyring.close().await.unwrap();
        story.until_state(|it| it.keyring == Keyring::Away).await;
    }
    assert_eq!((store.done("Unlock"), store.done("Prompt")), (0, 0));
}

/// The key goes with its device, whoever removes that: at once, or as soon as the keyring is
/// open.
#[tokio::test]
async fn a_device_that_another_hand_removes_takes_its_key_along() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let store = Store::default();
    for key in [&lantern, &bell] {
        store.put(&[SCHEMA, ("device", key)], &[4; 16]);
    }
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.another_hand_removes(bluez::ATTIC, BELL).await;
    until("its key is deleted", async || {
        store.secrets("device", &bell).is_empty()
    })
    .await;
    // And so does what else the daemon had of it.
    until("nothing is left of it", async || {
        !story.knows_on_the_disk(&bell)
    })
    .await;
    story.until_state(|it| !is_left_over(it, &bell)).await;
    assert!(story.knows_on_the_disk(&lantern));
    assert_eq!(store.secrets("device", &lantern).len(), 1);

    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    // Until the keyring opens, a person can see what it waits for.
    story.until_state(|it| is_left_over(it, &lantern)).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    store.lock(&keyring, false).await;
    until("its key is deleted too", async || {
        store.secrets("device", &lantern).is_empty()
    })
    .await;
    until("nothing is left of this one either", async || {
        !story.knows_on_the_disk(&lantern)
    })
    .await;
    story.until_state(|it| it.left_over.is_empty()).await;
    assert_eq!((store.done("Unlock"), store.done("Prompt")), (0, 0));
}

#[tokio::test]
async fn an_adapter_that_is_pulled_out_takes_no_key_along() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    // In the order in which BlueZ does it.
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    bluez::study_goes(&story.bluez).await;
    story.until_state(|it| it.adapters.len() == 1).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    // Who it belongs to is not in the state now.
    let now = story.state().await;
    let mut left = now.left_over.iter();
    let left = left.find(|it| it.key == lantern).unwrap();
    assert!(now.adapters.iter().all(|it| it.key != left.adapter_key));
    // The adapter comes again without it. What was said before that is forgotten.
    bluez::study_comes(&story.bluez, &story.radio).await;
    story.until_state(|it| is_left_over(it, &lantern)).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
}

impl Story {
    pub async fn has_a_policy(&mut self, device: &str) {
        let policy = DevicePolicyUpdate {
            key: device.into(),
            changes: DevicePolicyChange {
                reconnect_on_resume: Some(Some(true)),
                ..DevicePolicyChange::default()
            },
        };
        ask::<UpdateDevicePolicy>(&mut self.caller, &policy).await;
        assert!(self.keeps_a_policy_of(device));
    }

    pub fn keeps_a_policy_of(&self, device: &str) -> bool {
        let policies = self.home.join("state/known-device-policies.json");
        let policies = std::fs::read_to_string(policies).unwrap_or_default();
        policies.contains(device)
    }
}

/// It was removed while the keyring was locked, and the daemon that heard it is not there any
/// more. The next one has only the list, and a list is no reason to delete a key. But it says what
/// is left, and a person can remove that.
#[tokio::test]
async fn what_is_left_of_a_device_can_be_removed_by_a_person() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    story.has_a_policy(&lantern).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.until_state(|it| is_left_over(it, &lantern)).await;
    // Time enough to write down what it wants.
    tokio::time::sleep(Duration::from_secs(1)).await;
    story.begins_again().await;
    let now = story.until_state(|it| it.keyring == Keyring::Locked).await;
    let [left] = &now.left_over[..] else {
        panic!("{:?}", now.left_over);
    };
    assert_eq!((&left.key, left.has_key), (&lantern, true));
    assert_eq!(left.address, "02:00:00:00:00:01");
    assert_eq!(left.icon.as_deref(), Some("audio-headset"));
    assert!(now.adapters.iter().any(|it| it.key == left.adapter_key));
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let locked = Stage::Failed(Fault::Said(Trouble::KeyringLocked));
    assert_eq!(refused.stage, locked);

    store.lock(&keyring, false).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(!is_left_over(&removed.snapshot.unwrap(), &lantern));
    assert!(store.secrets("device", &lantern).is_empty());
    assert!(!story.knows_on_the_disk(&lantern));
    assert!(!story.keeps_a_policy_of(&lantern));
    // Now there is nothing of it, and no such device.
    let gone = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(gone.stage, Stage::Failed(Fault::Said(Trouble::NotThere)));
}

/// BlueZ has lost its list: it was cleared, or the system was installed anew and the home is the
/// same, or another system has the same home. To the daemon these are one: it begins, or BlueZ
/// does, and the list has less than the daemon remembers. Nobody has removed anything.
#[tokio::test]
async fn a_list_that_is_lost_deletes_nothing() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.has_a_policy(&bell).await;
    // The daemon begins, and then BlueZ begins again beside a daemon that runs.
    story.stops();
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.another_hand_removes(bluez::ATTIC, BELL).await;
    story.begins_again().await;
    for bluez_begins in [true, false] {
        story.until_state(|it| it.keyring == Keyring::Open).await;
        tokio::time::sleep(LONG).await;
        let now = story.until_state(|it| it.left_over.len() == 2).await;
        let has = |key: &str| {
            let mut all = now.left_over.iter();
            all.find(|it| it.key == key).unwrap().has_key
        };
        assert_eq!((has(&lantern), has(&bell)), (true, false));
        assert_eq!(store.secrets("device", &lantern).len(), 1);
        assert!(story.knows_on_the_disk(&bell) && story.keeps_a_policy_of(&bell));
        if bluez_begins {
            story.bluez.release_name("org.bluez").await.unwrap();
            let next = bluez::before_its_name(story.bus.builder(), &story.radio).await;
            story.bluez = next;
            story.another_hand_removes(bluez::STUDY, LANTERN).await;
            story.another_hand_removes(bluez::ATTIC, BELL).await;
            story.bluez.request_name("org.bluez").await.unwrap();
        }
    }
    // A search finds it, and then does not any more. BlueZ says so, and had not paired it.
    bluez::lantern_is_found(&story.bluez, &story.radio).await;
    story.until_state(|it| !is_left_over(it, &lantern)).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.until_state(|it| is_left_over(it, &lantern)).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
}

/// Longer than the daemon takes to be sure that a device is gone.
pub const LONG: Duration = Duration::from_secs(8);

/// It is not in the list of BlueZ once, and then it is again. Nobody has removed it.
#[tokio::test]
async fn a_device_that_is_missing_for_a_moment_keeps_its_key() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    bluez::lantern_comes(&story.bluez, &story.radio).await;
    story.until_state(|it| is_there(it, &lantern)).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
}

/// BlueZ stops, and says before that its devices go. The next one does not have them.
#[tokio::test]
async fn a_bluez_that_goes_takes_no_key_along() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    story.bluez.release_name("org.bluez").await.unwrap();
    story.bluez = bluez::before_its_name(story.bus.builder(), &story.radio).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.bluez.request_name("org.bluez").await.unwrap();
    story.until_state(|it| is_left_over(it, &lantern)).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
}

/// It was removed and is paired again before the keyring could be asked to let go of its key.
#[tokio::test]
async fn a_device_that_is_paired_again_while_the_keyring_is_locked_keeps_its_key() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    // Now it is certain that it was removed.
    story.until_state(|it| is_left_over(it, &lantern)).await;
    bluez::lantern_comes(&story.bluez, &story.radio).await;
    story.until_state(|it| is_there(it, &lantern)).await;
    store.lock(&keyring, false).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
}

/// Its adapter was pulled out and put in again so soon that it is there at every look.
#[tokio::test]
async fn an_adapter_that_goes_and_comes_takes_no_key_along() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    // After the first look, and before the second one.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    bluez::study_goes_and_comes(&story.bluez, &story.radio).await;
    story.until_state(|it| is_left_over(it, &lantern)).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
}

/// The keyring is asked to let go of the key of a device that is gone, and takes too long. The
/// key goes when it answers again.
#[tokio::test]
async fn the_key_of_a_removed_device_waits_for_a_slow_keyring() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.kept().slow = Duration::from_secs(7);
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    // Nobody else asks it for anything here.
    story.until_state(|it| it.keyring == Keyring::Away).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(story.knows_on_the_disk(&lantern));
    store.kept().slow = Duration::ZERO;
    until("its key is deleted", async || {
        store.secrets("device", &lantern).is_empty()
    })
    .await;
}

/// A device without a key needs no keyring to go.
#[tokio::test]
async fn nothing_is_left_of_a_device_without_a_key_that_another_hand_removes() {
    let mut story = Story::begins().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &bell)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    story.has_a_policy(&lantern).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.another_hand_removes(bluez::ATTIC, BELL).await;
    until("nothing is left of it", async || {
        !story.knows_on_the_disk(&lantern) && !story.keeps_a_policy_of(&lantern)
    })
    .await;
    // This one has a key, and waits for the keyring.
    assert!(story.knows_on_the_disk(&bell));
    assert_eq!(store.secrets("device", &bell).len(), 1);
}
