//! What the daemon still has of a device that BlueZ does not have any more: who can see it, who
//! can remove it, and that nobody but BlueZ and a person can make the daemon delete it.
use std::{collections::HashMap, time::Duration};

use bt_api::model::Keyring;
use zbus::{Connection, ObjectPath, Variant};

use super::{
    LANTERN, Story, address, bluez,
    fast_pair::{LONG, SCHEMA, is_left_over},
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
