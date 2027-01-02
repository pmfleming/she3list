//! What the daemon still has of a device that BlueZ does not have any more: who can see it, who
//! can remove it, and that nobody but BlueZ and a person can make the daemon delete it.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use bt_api::{
    bluetooth::{CancelOperation, OperateDevice, Power},
    model::{Keyring, Snapshot},
    params::{DeviceOperation, DeviceOperationParams, RequestParams, SetPowered},
    refusals::{Fault, NotBegun, Trouble},
    requests::{Operation, Stage},
};
use shelllist_daemon_core::socket::Refused;
use zbus::{Connection, ObjectPath, Variant};

use super::{
    LANTERN, Story, adapter, address, answer, ask, bluez,
    fast_pair::{LONG, SCHEMA, ends, is_left_over, is_there},
    keyring::Store,
    until,
};

const DEVICE: &str = "org.bluez.Device1";

/// Somebody on the bus who says to everybody what only BlueZ can know. The bus passes a signal
/// on to the one it is sent to, whatever that one listens to.
struct Forger {
    bus: Connection,
    to: Vec<String>,
}

impl Forger {
    async fn comes(story: &Story) -> Self {
        let bus = story.bus.builder().build().await.unwrap();
        let names = zbus::fdo::DBusProxy::new(&bus).await.unwrap();
        let names = names.list_names().await.unwrap();
        let known = [bus.unique_name(), story.bluez.unique_name()];
        let known = known.map(|it| it.unwrap().to_string());
        let names = names.into_iter().map(|it| it.to_string());
        let to = names
            .filter(|it| it.starts_with(':') && !known.contains(it))
            .collect();
        Self { bus, to }
    }

    async fn says<B>(&self, path: &str, interface: &str, member: &str, body: &B)
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        for to in &self.to {
            let to = Some(to.as_str());
            let said = self.bus.emit_signal(to, path, interface, member, body);
            said.await.unwrap();
        }
        // So that nothing of it is taken together with what comes next.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    async fn comes_and_is_paired(&self, device: &str) {
        let object = ObjectPath::try_from(device).unwrap();
        let interfaces = HashMap::from([(DEVICE, HashMap::<&str, Variant<'_>>::new())]);
        let manager = "org.freedesktop.DBus.ObjectManager";
        self.says("/", manager, "InterfacesAdded", &(object, interfaces))
            .await;
        let changed = HashMap::from([("Paired", Variant::from(true))]);
        let properties = "org.freedesktop.DBus.Properties";
        let body = (DEVICE, changed, Vec::<&str>::new());
        self.says(device, properties, "PropertiesChanged", &body)
            .await;
    }

    async fn goes(&self, path: &str, interface: &str) {
        let object = ObjectPath::try_from(path).unwrap();
        let manager = "org.freedesktop.DBus.ObjectManager";
        let body = (object, vec![interface]);
        self.says("/", manager, "InterfacesRemoved", &body).await;
    }
}

impl Story {
    /// BlueZ has lost the lantern while no daemon ran. The next daemon finds the keyring open,
    /// with a key for it. Gives the key of the device.
    async fn has_lost_the_lantern(&mut self, store: &Store) -> (String, Connection) {
        let lantern = self.device(LANTERN).await;
        store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
        let keyring = store.serve(self.bus.builder()).await;
        self.until_state(|it| it.keyring == Keyring::Open).await;
        until("it is on the disk", async || {
            self.knows_on_the_disk(&lantern)
        })
        .await;
        self.stops();
        self.another_hand_removes(bluez::STUDY, LANTERN).await;
        self.begins_again().await;
        self.until_state(|it| it.keyring == Keyring::Open && is_left_over(it, &lantern))
            .await;
        (lantern, keyring)
    }
}

fn remove(key: &str) -> DeviceOperationParams {
    DeviceOperationParams {
        key: key.into(),
        operation: DeviceOperation::Remove,
    }
}

const NOT_THERE: Stage = Stage::Failed(Fault::Said(Trouble::NotThere));

/// Everybody on the system bus can send a signal to the daemon. That a device was paired and is
/// removed it believes only of BlueZ.
#[tokio::test]
async fn a_word_that_is_not_of_bluez_deletes_nothing_and_writes_nothing_down() {
    let mut story = Story::begins().await;
    let store = Store::default();
    let (lantern, _keyring) = story.has_lost_the_lantern(&store).await;
    let forger = Forger::comes(&story).await;
    for last in [LANTERN, "09"] {
        let path = bluez::device(bluez::STUDY, last);
        forger.comes_and_is_paired(&path).await;
        forger.goes(&path, DEVICE).await;
    }
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
    // There is no such device.
    assert!(!story.knows_on_the_disk(&address("09")));
}

/// After that the daemon would hear nothing of its devices any more.
#[tokio::test]
async fn an_adapter_is_not_gone_because_somebody_says_so() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    let forger = Forger::comes(&story).await;
    forger.goes(bluez::STUDY, "org.bluez.Adapter1").await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    until("its key is deleted", async || {
        store.secrets("device", &lantern).is_empty()
    })
    .await;
}

/// It was removed while the keyring was locked. Then a search finds it, and that is seen when the
/// keyring opens. From then on it is as if nobody had removed it: if BlueZ does not have it any
/// more later, nobody has said why.
#[tokio::test]
async fn a_device_that_was_there_again_is_not_removed_any_more() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    store.lock(&keyring, true).await;
    story.until_state(|it| it.keyring == Keyring::Locked).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    tokio::time::sleep(LONG).await;
    bluez::lantern_is_found(&story.bluez, &story.radio).await;
    story.until_state(|it| !is_left_over(it, &lantern)).await;
    for (locked, now) in [(false, Keyring::Open), (true, Keyring::Locked)] {
        store.lock(&keyring, locked).await;
        story.until_state(|it| it.keyring == now).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    story.until_state(|it| is_left_over(it, &lantern)).await;
    store.lock(&keyring, false).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
}

/// Somebody has thrown it away, or the machine has another one now. What the daemon has of its
/// devices is told, and goes when a person says so.
#[tokio::test]
async fn what_is_left_of_an_adapter_that_never_returns_can_be_removed() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let study = story.adapter(super::STUDY).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    until("it is on the disk", async || {
        story.knows_on_the_disk(&lantern)
    })
    .await;
    story.stops();
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    bluez::study_goes(&story.bluez).await;
    story.begins_again().await;
    let now = story
        .until_state(|it| it.keyring == Keyring::Open && is_left_over(it, &lantern))
        .await;
    let [left] = &now.left_over[..] else {
        panic!("{:?}", now.left_over);
    };
    assert_eq!((&left.address, left.has_key), (&address(LANTERN), true));
    assert_eq!(left.adapter_key, study);
    assert!(now.adapters.iter().all(|it| it.key != study));
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);

    let removed = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(removed.stage, Stage::Completed);
    assert!(removed.snapshot.unwrap().left_over.is_empty());
    assert!(store.secrets("device", &lantern).is_empty());
    assert!(!story.knows_on_the_disk(&lantern));
    let gone = ends(&mut story.caller, &lantern, DeviceOperation::Remove).await;
    assert_eq!(gone.stage, NOT_THERE);
}

/// Until it is certain that BlueZ has removed it, and the key is deleted, it is in this list. At
/// no time is there a key that no list speaks of.
#[tokio::test]
async fn a_device_that_another_hand_removes_is_left_over_until_its_key_is_deleted() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    store.put(&[SCHEMA, ("device", &lantern)], &[4; 16]);
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    story.another_hand_removes(bluez::STUDY, LANTERN).await;
    let since = Instant::now();
    loop {
        // In this order: what was deleted in between may still be told.
        let has_key = !store.secrets("device", &lantern).is_empty();
        let now = story.state().await;
        let (there, left) = (is_there(&now, &lantern), is_left_over(&now, &lantern));
        let still = !store.secrets("device", &lantern).is_empty();
        assert!(
            there || left || !(has_key && still),
            "{:?}",
            since.elapsed()
        );
        if !still && !there && !left {
            break;
        }
        assert!(since.elapsed() < super::peer::PATIENCE, "the key stays");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The daemon looks twice before it deletes what a person wants removed, and that takes seconds.
/// Meanwhile the work is under way like any other: it is told, it keeps others out, and it can be
/// given up without a trace.
#[tokio::test]
async fn the_removal_of_what_is_left_is_work_like_any_other() {
    let mut story = Story::begins().await;
    let store = Store::default();
    let (lantern, _keyring) = story.has_lost_the_lantern(&store).await;
    let mut other = story.other().await;
    let params = remove(&lantern);

    let mut asked = story.caller.ask::<OperateDevice>(&params).await.unwrap();
    let begun = asked.answer().await.unwrap().unwrap();
    assert!(!begun.stage.is_over(), "{begun:?}");
    let busy = answer::<OperateDevice>(&mut other, &params).await;
    assert_eq!(busy, Err(Refused::Said(NotBegun::DeviceBusy)));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(is_left_over(&*story.state().await, &lantern));
    let which = RequestParams {
        request_id: begun.request_id,
    };
    let ended = ask::<CancelOperation>(&mut story.caller, &which).await;
    assert_eq!(ended.stage, Stage::Cancelled);
    tokio::time::sleep(LONG).await;
    assert_eq!(store.secrets("device", &lantern).len(), 1);
    assert!(is_left_over(&*story.state().await, &lantern));
    assert!(story.knows_on_the_disk(&lantern));

    let since = Instant::now();
    let mut asked = story.caller.ask::<OperateDevice>(&params).await.unwrap();
    let begun = asked.answer().await.unwrap().unwrap();
    let mut told = asked.then();
    let mut stages = vec![begun.stage];
    let last: Operation = loop {
        let next = told.until(|_| true).await.unwrap();
        if stages.last() != Some(&next.stage) {
            stages.push(next.stage);
        }
        if next.stage.is_over() {
            break next;
        }
    };
    assert!(since.elapsed() >= Duration::from_secs(5));
    let (end, before) = stages.split_last().unwrap();
    assert_eq!(end, &Stage::Completed);
    let before_the_end = |it: &Stage| matches!(it, Stage::Queued | Stage::Running);
    assert!(before.iter().all(before_the_end), "{stages:?}");
    assert!(before.contains(&Stage::Running), "{stages:?}");
    assert!(!is_left_over(&last.snapshot.unwrap(), &lantern));
    assert!(store.secrets("device", &lantern).is_empty());
}

/// BlueZ has it again between the two looks. So it is a device like any other, and a person wants it
/// removed: BlueZ removes it, and its key goes with it.
#[tokio::test]
async fn a_device_that_comes_back_while_its_rest_is_removed_is_removed_as_a_whole() {
    let mut story = Story::begins().await;
    let store = Store::default();
    let (lantern, _keyring) = story.has_lost_the_lantern(&store).await;
    let held = story.radio.held.clone();
    held.hold("RemoveDevice");
    let params = remove(&lantern);
    let mut asked = story.caller.ask::<OperateDevice>(&params).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    bluez::lantern_comes(&story.bluez, &story.radio).await;
    // The second look has found it.
    story.is_held("RemoveDevice").await;
    held.release();
    let last = asked.then().until(|it| it.stage.is_over()).await.unwrap();
    assert_eq!(last.stage, Stage::Completed);
    assert!(store.secrets("device", &lantern).is_empty());
    story
        .until_state(|it| !is_there(it, &lantern) && it.left_over.is_empty())
        .await;
    assert!(!story.knows_on_the_disk(&lantern));
}

/// The daemon of the old shell had its keys under the same attributes. They stay there, and this
/// daemon remembers nothing of a device that it does not know.
#[tokio::test]
async fn a_key_of_a_device_that_was_never_known_is_not_written_down() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let store = Store::default();
    for device in [&lantern, "device-old-lantern"] {
        store.put(&[SCHEMA, ("device", device)], &[4; 16]);
    }
    let _keyring = store.serve(story.bus.builder()).await;
    story.until_state(|it| it.keyring == Keyring::Open).await;
    until("its own device is on the disk", async || {
        story.knows_on_the_disk("with_account_key")
    })
    .await;
    assert!(story.knows_on_the_disk(&lantern));
    assert!(!story.knows_on_the_disk("device-old-lantern"));
    assert_eq!(store.secrets("device", "device-old-lantern").len(), 1);
}

/// Nor is it believed of anybody else that BlueZ has stopped, or that the machine wakes up. The
/// first would take everything away from the callers, and the second turns Bluetooth on again.
#[tokio::test]
async fn only_the_bus_says_who_is_gone_and_only_logind_who_wakes_up() {
    let mut story = Story::begins().await;
    let logind = story.bus.builder().name("org.freedesktop.login1");
    let logind = logind.build().await.unwrap();
    story.begins_again().await;
    let study = story.adapter(super::STUDY).await;
    let on = SetPowered {
        adapter_key: Some(study),
        powered: true,
    };
    ask::<Power>(&mut story.caller, &on).await;
    let powered = |it: &Snapshot| adapter(it, super::STUDY).powered;
    // With another program, so the daemon does not want it.
    let forger = Forger::comes(&story).await;
    let hand = zbus::Proxy::new(&forger.bus, "org.bluez", bluez::STUDY, "org.bluez.Adapter1");
    let off = hand.await.unwrap();
    off.set_property("Powered", false).await.unwrap();
    story.until_state(|it| !powered(it)).await;

    let bus = "org.freedesktop.DBus";
    let owner = story.bluez.unique_name().unwrap().to_string();
    let gone = ("org.bluez", owner.as_str(), "");
    forger
        .says("/org/freedesktop/DBus", bus, "NameOwnerChanged", &gone)
        .await;
    let (path, manager) = ("/org/freedesktop/login1", "org.freedesktop.login1.Manager");
    for asleep in [true, false] {
        let member = "PrepareForSleep";
        forger.says(path, manager, member, &(asleep,)).await;
        // Without BlueZ there would be no state.
        assert!(!powered(&*story.state().await), "{asleep}");
    }
    let wakes = logind.emit_signal(None::<&str>, path, manager, "PrepareForSleep", &(false,));
    wakes.await.unwrap();
    story.until_state(powered).await;
}
