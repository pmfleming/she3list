use std::{collections::HashMap, time::Duration};

use bluer::{Address, DeviceEvent, DeviceProperty};
use futures::{StreamExt, stream};
use tokio::time::Instant;

use super::{
    ADVERTISEMENT_REFRESH_INTERVAL, AdvertisementRefresh, DeviceFollowUp, Event, Watches,
    device_follow_up, device_key, ended_device, is_advertisement_change,
};

fn address() -> Address {
    "AA:BB:CC:DD:EE:01".parse().unwrap()
}

#[test]
fn only_per_device_subscriptions_recover_without_restarting_the_monitor() {
    let key = device_key("hci0", address());
    assert_eq!(key, "hci0/AA:BB:CC:DD:EE:01");
    assert_eq!(ended_device(&key), Some(("hci0", address())));
    for fatal in ["session", "disconnects", "hci0", "hci0/not-an-address"] {
        assert_eq!(ended_device(fatal), None, "{fatal}");
    }
}

#[test]
fn a_device_that_only_lost_an_interface_keeps_its_watch_and_history() {
    // Battery1 removed at disconnect: the device is still exported.
    assert_eq!(
        device_follow_up(Some(false)),
        DeviceFollowUp {
            watch: true,
            forget_history: false,
            disconnected: true,
        }
    );
    // An unrelated interface went away while the link stayed up.
    assert_eq!(
        device_follow_up(Some(true)),
        DeviceFollowUp {
            watch: true,
            forget_history: false,
            disconnected: false,
        }
    );
    // Device1 itself is gone.
    assert_eq!(
        device_follow_up(None),
        DeviceFollowUp {
            watch: false,
            forget_history: true,
            disconnected: true,
        }
    );
}

#[tokio::test]
async fn an_ended_stream_reports_its_key_but_a_removed_watch_stays_silent() {
    let mut watches = Watches::default();
    let ended = device_key("hci0", address());
    watches.insert(ended.clone(), stream::empty().boxed());
    let Some(Event::Ended(key)) = watches.streams.next().await else {
        panic!("a finished subscription must report Ended");
    };
    assert_eq!(key, ended);
    // The handle remains until the monitor reconciles the device.
    assert!(watches.handles.contains_key(&ended));

    watches.remove(&ended);
    let removed = device_key("hci0", "AA:BB:CC:DD:EE:02".parse().unwrap());
    watches.insert(removed.clone(), stream::pending().boxed());
    watches.remove(&removed);
    assert!(watches.handles.is_empty());
    assert!(
        watches.streams.next().await.is_none(),
        "aborted watches must not report Ended"
    );
}

#[tokio::test]
async fn re_arming_a_key_replaces_the_ended_watch() {
    let mut watches = Watches::default();
    let key = device_key("hci0", address());
    watches.insert(key.clone(), stream::empty().boxed());
    assert!(matches!(
        watches.streams.next().await,
        Some(Event::Ended(_))
    ));
    watches.remove(&key);
    watches.insert(
        key.clone(),
        stream::iter([Event::Device(
            "hci0".into(),
            address(),
            DeviceEvent::PropertyChanged(DeviceProperty::Connected(false)),
        )])
        .boxed(),
    );
    assert!(matches!(
        watches.streams.next().await,
        Some(Event::Device(
            _,
            _,
            DeviceEvent::PropertyChanged(DeviceProperty::Connected(false))
        ))
    ));
}

#[test]
fn advertisement_churn_is_throttled_but_state_changes_are_not() {
    let device = |property| {
        Event::Device(
            "hci0".into(),
            address(),
            DeviceEvent::PropertyChanged(property),
        )
    };
    for churn in [
        DeviceProperty::Rssi(-60),
        DeviceProperty::TxPower(4),
        DeviceProperty::ManufacturerData(HashMap::new()),
        DeviceProperty::ServiceData(HashMap::new()),
    ] {
        assert!(is_advertisement_change(&device(churn)));
    }
    for state in [
        DeviceProperty::Connected(true),
        DeviceProperty::Paired(true),
        DeviceProperty::Alias("Headphones".into()),
        DeviceProperty::BatteryPercentage(50),
    ] {
        assert!(!is_advertisement_change(&device(state)));
    }
    assert!(!is_advertisement_change(&Event::Ended("hci0".into())));
}

#[test]
fn advertisement_refresh_publishes_at_most_once_per_interval() {
    let start = Instant::now();
    let mut refresh = AdvertisementRefresh::default();
    assert!(refresh.changed(start), "the first change publishes at once");
    refresh.published(start);
    assert_eq!(refresh.deadline(), None);

    let burst = start + Duration::from_millis(10);
    assert!(!refresh.changed(burst));
    assert!(!refresh.changed(burst + Duration::from_millis(100)));
    assert_eq!(
        refresh.deadline(),
        Some(start + ADVERTISEMENT_REFRESH_INTERVAL),
        "held changes publish when the interval ends"
    );

    // Any other publication carries the held change.
    let other = start + Duration::from_millis(150);
    refresh.published(other);
    assert_eq!(refresh.deadline(), None);
    assert!(!refresh.changed(other + Duration::from_millis(1)));
    let later = other + ADVERTISEMENT_REFRESH_INTERVAL;
    assert!(refresh.changed(later));
}
