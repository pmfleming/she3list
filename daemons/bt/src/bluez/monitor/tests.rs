use std::time::Duration;

use tokio::time::Instant;

use super::{
    ADVERTISEMENT_REFRESH_INTERVAL, AdvertisementRefresh, Change, Event, is_advertisement_change,
};

#[test]
fn advertisement_churn_is_throttled_but_state_changes_are_not() {
    let of_device = |change| {
        let address = "AA:BB:CC:DD:EE:01".parse().unwrap();
        Event::Device("hci0".into(), address, change)
    };
    for churn in [Change::Rssi(-60), Change::Advertisement] {
        assert!(is_advertisement_change(&of_device(churn)));
    }
    for state in [Change::Connected(true), Change::Paired(true), Change::Other] {
        assert!(!is_advertisement_change(&of_device(state)));
    }
    assert!(!is_advertisement_change(&Event::Other));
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
