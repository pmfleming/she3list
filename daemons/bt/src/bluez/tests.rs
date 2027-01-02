//! What two do at once with a made-up BlueZ.
use std::{process::Command, sync::Arc, time::Duration};

use super::BluezBackend;
use crate::{Config, backend::BluetoothBackend, test_bus};
use bt_api::params::DeviceOperation;

#[allow(dead_code)]
#[path = "../../tests/made_up/bluez.rs"]
mod made_up;

/// A snapshot that has read BlueZ before the removal, and comes to an end after it, would
/// remember the device again. So the removal waits for it.
///
/// In a process of its own, because the address of the system bus is in its environment.
#[test]
fn a_device_that_is_removed_during_a_snapshot_is_not_remembered() {
    const NAME: &str = "bluez::tests::a_device_that_is_removed_during_a_snapshot_is_not_remembered";
    const BUS: &str = "DBUS_SYSTEM_BUS_ADDRESS";
    const INSIDE: &str = "BT_DAEMON_TEST_REMOVAL";
    if std::env::var_os(INSIDE).is_none() {
        let bus = test_bus::Bus::new();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env(INSIDE, "1")
            .env(BUS, &bus.address)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(removed_during_a_snapshot(&std::env::var(BUS).unwrap()));
}

async fn removed_during_a_snapshot(bus: &str) {
    let radio = made_up::Radio {
        connects: Arc::new(std::sync::Mutex::new(made_up::Connects::Well)),
        agent: Arc::default(),
        held: Default::default(),
    };
    let _bluez = made_up::serve(zbus::connection::Builder::address(bus), &radio).await;
    let state = tempfile::tempdir().unwrap();
    let config = Config {
        state_dir: Some(state.path().into()),
        fast_pair_models: Some(state.path().join("no-models.json")),
        ..Config::default()
    };
    let backend = Arc::new(BluezBackend::new(&config).await.unwrap());
    let now = backend.snapshot().await.unwrap();
    let mut devices = now.devices.iter();
    let lantern = devices.find(|it| it.identity.address == "02:00:00:00:00:01");
    let lantern = lantern.unwrap().key.clone();

    // The next one has read what BlueZ has, and can go no further.
    radio.held.hold("Modalias");
    let observations = backend.observations.lock().await;
    let (looks, removes) = (Arc::clone(&backend), Arc::clone(&backend));
    let snapshot = tokio::spawn(async move { looks.snapshot().await });
    until("the look", || radio.held.waiting("Modalias") > 0).await;
    // Others look too, and one of them may have been the first.
    tokio::time::sleep(Duration::from_millis(300)).await;
    radio.held.release();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let key = lantern.clone();
    let removal = tokio::spawn(async move {
        let remove = DeviceOperation::Remove;
        removes
            .device_operation(&key, &remove, Arc::new(|_| ()))
            .await
    });
    let removed = || {
        let answered = radio.held.answered.lock().unwrap();
        answered.iter().any(|it| it == "RemoveDevice")
    };
    until("the removal", removed).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(observations);
    snapshot.await.unwrap().unwrap();
    let after = removal.await.unwrap().unwrap().unwrap();
    assert!(after.devices.iter().all(|it| it.key != lantern));
    backend.identities.flush().await.unwrap();
    let known = std::fs::read_to_string(state.path().join("device-identities.json")).unwrap();
    assert!(!known.contains("02:00:00:00:00:01"), "{known}");
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let wait = tokio::time::timeout(Duration::from_secs(20), wait).await;
    wait.unwrap_or_else(|_| panic!("never: {what}"));
}

/// Whoever hears that BlueZ is not there waits for it. So only that is called so.
#[test]
fn only_a_bluez_that_is_not_there_is_away() {
    use bt_api::refusals::Trouble;
    use shelllist_daemon_core::socket::Refused;
    use shelllist_daemon_tokio::frames::refusal;

    for (name, word) in [
        ("ServiceUnknown", Some(Trouble::BluezAway)),
        ("NameHasNoOwner", Some(Trouble::BluezAway)),
        ("NoReply", Some(Trouble::BluezAway)),
        ("Disconnected", Some(Trouble::BluezAway)),
        ("Timeout", Some(Trouble::Late)),
        ("LimitsExceeded", Some(Trouble::Busy)),
        ("UnknownObject", Some(Trouble::NotThere)),
        // What the library under BlueR says when it does not know, and what nobody expects.
        ("Failed", None),
        ("InvalidArgs", None),
    ] {
        let name = format!("org.freedesktop.DBus.Error.{name}");
        let error = bluer::Error::from(dbus::Error::new_custom(&name, "made up"));
        let told = super::bluez_result::<()>(Err(error), "do something").unwrap_err();
        match (refusal::<Trouble>(told), word) {
            (Refused::Said(said), Some(word)) => assert_eq!(said, word, "{name}"),
            (Refused::Failed { .. }, None) => {}
            (told, _) => panic!("{name}: {told:?}"),
        }
    }
}
