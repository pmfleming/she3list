//! When a device is taken as removed, and when not.
use std::time::Duration;

use super::{
    super::{
        BluezBackend, monitor,
        tests::{alone, bus, made_up, there},
    },
    Look, Missing, When,
};
use crate::{backend::BluetoothBackend, keyring::made_up::Store};

fn when(bluez: &str, adapters: u64) -> When {
    let bluez = bluez.into();
    When { bluez, adapters }
}

#[test]
fn only_what_is_missing_under_the_same_circumstances_counts() {
    let look = Look {
        when: when(":1.5", 2),
        missing: Missing {
            devices: ["a".into()].into(),
            with_their_adapter: ["c".into()].into(),
        },
    };
    assert!(look.has_missed("a", &when(":1.5", 2)));
    assert!(!look.has_missed("b", &when(":1.5", 2)));
    // It may have gone with its adapter.
    assert!(!look.has_missed("c", &when(":1.5", 2)));
    // Another BlueZ, and an adapter that came or went.
    assert!(!look.has_missed("a", &when(":1.6", 2)));
    assert!(!look.has_missed("a", &when(":1.5", 3)));
}

/// That a key may be left is said of one that could not be deleted, and of nothing else. BlueZ
/// has removed a device here, and does not answer any more.
#[test]
fn no_key_is_called_left_when_bluez_does_not_answer() {
    let Some(log) = alone(
        "gone::tests::no_key_is_called_left_when_bluez_does_not_answer",
        async || {
            let (bluez, _, backend, _state) = there().await;
            let store = Store::default();
            let _keyring = store.serve(bus()).await;
            let story = async {
                let path = made_up::device(made_up::STUDY, "01");
                let server = bluez.object_server();
                server.remove::<made_up::Device, _>(path).await.unwrap();
                tokio::time::sleep(Duration::from_millis(300)).await;
                bluez.release_name("org.bluez").await.unwrap();
                tokio::time::sleep(Duration::from_secs(3)).await;
            };
            looks_after_keys(&backend, story).await;
        },
    ) else {
        return;
    };
    assert!(log.contains("the keyring is open"), "{log}");
    assert!(!log.contains("its key may still be"), "{log}");
    assert!(!log.contains("listing failed"), "{log}");
}

/// The daemon makes a new backend when BlueZ is another one. It may look before it knows, and
/// what the one said says nothing about the list of the other then either.
#[test]
fn the_word_of_one_bluez_does_not_count_for_another() {
    alone(
        "gone::tests::the_word_of_one_bluez_does_not_count_for_another",
        async || {
            let (bluez, radio, backend, _state) = there().await;
            let now = backend.snapshot().await.unwrap();
            let mut devices = now.devices.iter();
            let lantern = devices.find(|it| it.identity.address == "02:00:00:00:00:01");
            let lantern = lantern.unwrap().key.clone();
            let store = Store::default();
            let schema = "org.laufan.BluetoothDaemon.FastPairAccountKey";
            store.put(&[("xdg:schema", schema), ("device", &lantern)], &[4; 16]);
            let path = made_up::device(made_up::STUDY, "01");
            let _keyring = store.serve(bus()).await;
            let story = async {
                let server = bluez.object_server();
                server.remove::<made_up::Device, _>(&*path).await.unwrap();
                // After the first look, and before the second one.
                tokio::time::sleep(Duration::from_millis(3500)).await;
                bluez.release_name("org.bluez").await.unwrap();
                let next = made_up::before_its_name(bus(), &radio).await;
                let server = next.object_server();
                server.remove::<made_up::Device, _>(&*path).await.unwrap();
                next.request_name("org.bluez").await.unwrap();
                tokio::time::sleep(Duration::from_secs(8)).await;
                assert_eq!(store.secrets("device", &lantern).len(), 1);
            };
            looks_after_keys(&backend, story).await;
        },
    );
}

/// As the daemon does it, and only this, until the end of `story`.
async fn looks_after_keys(backend: &BluezBackend, story: impl Future<Output = ()>) {
    let session = bus().build().await.unwrap();
    let hearing = monitor::begin(backend).await.unwrap();
    tokio::select! {
        () = backend.keyring.watch(session) => {}
        () = super::run(backend) => {}
        ended = monitor::run(backend, hearing) => panic!("{ended:?}"),
        () = story => {}
    }
}

#[test]
fn a_device_that_is_removed_here_is_known_until_that_is_over() {
    let goings = super::Goings::default();
    let removed = goings.is_removed_here("a");
    // BlueZ may begin anew meanwhile.
    goings.begin(":1.5".into(), ["a".into()].into());
    assert!(goings.is_being_removed("a") && !goings.is_being_removed("b"));
    drop(removed);
    assert!(!goings.is_being_removed("a"));
}
