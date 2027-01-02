//! When a device is taken as gone, and when not.
use std::time::Duration;

use super::{
    super::{
        BluezBackend,
        tests::{alone, bus, made_up, there},
    },
    Look,
};
use crate::{backend::BluetoothBackend, keyring::made_up::Store};

fn look(bluez: &str, adapters: u64, missing: &[&str]) -> Look {
    Look {
        bluez: bluez.into(),
        adapters,
        missing: missing.iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn only_what_is_missing_twice_under_the_same_circumstances_is_gone() {
    let before = look(":1.5", 2, &["a", "b"]);
    let both = before.and(&look(":1.5", 2, &["b", "c"]));
    assert_eq!(both.into_iter().collect::<Vec<_>>(), ["b"]);
    assert!(before.and(&look(":1.5", 2, &[])).is_empty());
    // Another BlueZ, and an adapter that came or went.
    assert!(before.and(&look(":1.6", 2, &["a", "b"])).is_empty());
    assert!(before.and(&look(":1.5", 3, &["a", "b"])).is_empty());
}

/// That a key may be left is said of one that could not be deleted, and of nothing else. BlueZ
/// does not answer here, and nobody has removed anything.
#[test]
fn no_key_is_called_left_when_bluez_does_not_answer() {
    let Some(log) = alone(
        "gone::tests::no_key_is_called_left_when_bluez_does_not_answer",
        async || {
            let (bluez, _, backend, _state) = there().await;
            let store = Store::default();
            let _keyring = store.serve(bus()).await;
            bluez.release_name("org.bluez").await.unwrap();
            looks_after_keys(&backend, tokio::time::sleep(Duration::from_secs(3))).await;
        },
    ) else {
        return;
    };
    assert!(log.contains("the keyring is open"), "{log}");
    assert!(!log.contains("its key may still be"), "{log}");
    assert!(!log.contains("listing failed"), "{log}");
}

/// The daemon makes a new backend when BlueZ is another one. It may look before it knows, and
/// what the one did not have and the other does not have yet is not compared then either.
#[test]
fn two_looks_at_two_bluez_delete_no_key() {
    alone(
        "gone::tests::two_looks_at_two_bluez_delete_no_key",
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
            let server = bluez.object_server();
            server.remove::<made_up::Device, _>(&*path).await.unwrap();
            let _keyring = store.serve(bus()).await;
            let story = async {
                // After the first look, and before the second one.
                tokio::time::sleep(Duration::from_millis(3500)).await;
                bluez.release_name("org.bluez").await.unwrap();
                let next = made_up::serve(bus(), &radio).await;
                let server = next.object_server();
                server.remove::<made_up::Device, _>(&*path).await.unwrap();
                // After the second look, and before the third one.
                tokio::time::sleep(Duration::from_secs(5)).await;
                assert_eq!(store.secrets("device", &lantern).len(), 1);
                made_up::lantern_comes(&next, &radio).await;
                tokio::time::sleep(Duration::from_secs(6)).await;
                assert_eq!(store.secrets("device", &lantern).len(), 1);
            };
            looks_after_keys(&backend, story).await;
        },
    );
}

/// As the daemon does it, and only this, until the end of `story`.
async fn looks_after_keys(backend: &BluezBackend, story: impl Future<Output = ()>) {
    let session = bus().build().await.unwrap();
    tokio::select! {
        () = backend.keyring.watch(session) => {}
        () = super::run(backend) => {}
        () = story => {}
    }
}
