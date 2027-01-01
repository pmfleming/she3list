//! Fast Pair and the keyring: pairing waits for it, and a key that is in there is not left
//! behind without a word.
use bt_api::{
    bluetooth::{Changed, OperateDevice},
    model::{Keyring, Provisioning, Seen},
    params::{DeviceOperation, DeviceOperationParams},
    refusals::{Fault, Trouble},
    requests::{Operation, Stage},
};
use shelllist_daemon_core::socket::Ended;

use super::{Caller, KEYBOARD, LANTERN, Story, device, keyring::Store};

/// The base point of the curve: a public key that is right, and nobody's.
pub const PUBLIC_KEY: &str = "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296\
                              4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";
const SCHEMA: (&str, &str) = (
    "xdg:schema",
    "org.laufan.BluetoothDaemon.FastPairAccountKey",
);

async fn ends(caller: &mut Caller, key: &str, operation: DeviceOperation) -> Operation {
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
    story.until_state(|it| it.keyring == Keyring::Locked).await;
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
    // Nobody had asked for a window.
    assert_eq!((store.done("Unlock"), store.done("Prompt")), (0, 0));
    assert!(
        !story
            .home
            .join("state/fast-pair-account-keys.json")
            .exists()
    );
}

#[tokio::test]
async fn a_device_is_removed_with_its_key_or_not_at_all() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    store.put(&[SCHEMA, ("device", "device-of-before")], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;

    store.lock(&keyring, true).await;
    let mut told = story.caller.watch::<Changed>(&()).await.unwrap();
    let locked = |it: &bt_api::model::Bluetooth| match &it.seen {
        Seen::There(now) => now.keyring == Keyring::Locked,
        _ => false,
    };
    told.until(locked).await.unwrap();
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let said = Stage::Failed(Fault::Said(Trouble::KeyringLocked));
    assert_eq!(refused.stage, said);
    assert!(device(&*story.state().await, LANTERN).state.paired);
    assert_eq!(store.secrets("device", &lantern).len(), 1);

    store.lock(&keyring, false).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(store.secrets("device", &lantern).is_empty());
    assert_eq!(store.secrets("device", "device-of-before").len(), 1);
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

    // The keyring goes, and nobody can take the key out of it. So the device stays too.
    keyring.close().await.unwrap();
    story.until_state(|it| it.keyring == Keyring::Away).await;
    let refused = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    let said = Stage::Failed(Fault::Said(Trouble::KeyringAway));
    assert_eq!(refused.stage, said);
    assert!(device(&*story.state().await, LANTERN).state.paired);
    assert_eq!(store.secrets("device", &lantern).len(), 1);
}
