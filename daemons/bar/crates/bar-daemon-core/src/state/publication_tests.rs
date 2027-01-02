//! What the callers of a daemon are told, as they read it.
use bar_api::{
    power::{
        battery::{BatteryChanged, BatteryState},
        profile::{PowerProfileChanged, PowerProfileState},
        sleep::PowerSleepChanged,
    },
    status::HardwareChanged,
};
use futures::{FutureExt as _, StreamExt as _};
use shelllist_daemon_core::{
    api::Watch as _,
    socket::{Ended, Event, Refused, Unknown},
};
use shelllist_daemon_tokio::frames::Change;

use crate::state::StateStore;

fn battery(percentage: u8) -> BatteryState {
    BatteryState {
        available: true,
        percentage,
        ..Default::default()
    }
}

fn profile(active: &str) -> PowerProfileState {
    PowerProfileState {
        available: true,
        profile: active.into(),
        ..Default::default()
    }
}

/// An answer, a snapshot and an event give one state with one number, a state that is
/// equal to the one before has no number, and what one stream does leaves the others alone.
#[tokio::test]
async fn a_state_has_one_number_wherever_it_is_told() {
    let store = StateStore::default();
    let first = store.published::<BatteryChanged>().await;
    assert_eq!(first.publication.revision, 1);
    let profile = store.published::<PowerProfileChanged>().await;
    let mut told = store.feeds[BatteryChanged::NAME].listen();
    store.update_battery(battery(42)).await;
    store.update_battery(battery(42)).await;
    let now = store.published::<BatteryChanged>().await;
    assert_eq!((now.publication.revision, now.percentage), (2, 42));
    assert_eq!(now.publication.epoch, first.publication.epoch);
    let Some(Change::Event(body)) = told.next().await else {
        panic!("no event");
    };
    let event = BatteryChanged::read_event(&body).unwrap();
    assert_eq!(event, Event::State(now.clone()));
    assert!(told.next().now_or_never().is_none(), "told twice");
    let snapshot = store.power_snapshot().await;
    assert_eq!(snapshot.battery, now);
    assert_eq!(snapshot.power_profile, profile);
}

/// Two stores, as before and after a restart: the numbers of one say nothing about the
/// states of the other.
#[tokio::test]
async fn another_start_of_the_daemon_has_another_epoch() {
    let (one, other) = (StateStore::default(), StateStore::default());
    let one = one.published::<BatteryChanged>().await;
    let other = other.published::<BatteryChanged>().await;
    assert_ne!(one.publication.epoch, other.publication.epoch);
}

/// Every step of the battery is told. Whoever is too slow hears how many were lost, and
/// of the profile only the newest state.
#[tokio::test]
async fn a_slow_listener_hears_what_it_has_missed() {
    let store = StateStore::default();
    let mut batteries = store.feeds[BatteryChanged::NAME].listen();
    let mut profiles = store.feeds[PowerProfileChanged::NAME].listen();
    for percentage in 0..130 {
        store.update_battery(battery(percentage)).await;
    }
    for active in ["balanced", "performance", "power-saver"] {
        store.update_power_profile(profile(active)).await;
    }
    let Some(Change::Lost(lost)) = batteries.next().await else {
        panic!("nothing was lost");
    };
    assert_eq!(lost, 2);
    for percentage in 2..130 {
        let Some(Change::Event(body)) = batteries.next().await else {
            panic!("no event");
        };
        let Event::State(state) = BatteryChanged::read_event(&body).unwrap() else {
            panic!("no state");
        };
        assert_eq!(state.percentage, percentage);
    }
    let Some(Change::Event(body)) = profiles.next().await else {
        panic!("no event");
    };
    let Event::State(state) = PowerProfileChanged::read_event(&body).unwrap() else {
        panic!("no state");
    };
    assert_eq!(&*state.profile, "power-saver");
    assert!(profiles.next().now_or_never().is_none());
}

/// `bar-api` names these three to those who write a panel. Of all others a state can be left out
/// without a word.
#[test]
fn three_streams_tell_every_step() {
    let store = StateStore::default();
    let every = store
        .feeds
        .iter()
        .filter(|(_, feed)| feed.tells_every_step());
    let every: Vec<_> = every.map(|(name, _)| *name).collect();
    let named = [
        BatteryChanged::NAME,
        HardwareChanged::NAME,
        PowerSleepChanged::NAME,
    ];
    assert_eq!(every, named);
}

/// What nobody listened to is counted and not told later: who comes now begins with the newest
/// state, and hears only what changes after it.
#[tokio::test]
async fn whoever_comes_later_begins_with_the_newest_state() {
    let store = StateStore::default();
    for percentage in [10, 20] {
        store.update_battery(battery(percentage)).await;
    }
    let now = store.published::<BatteryChanged>().await;
    assert_eq!((now.publication.revision, now.percentage), (3, 20));
    let mut told = store.told::<BatteryChanged>();
    assert!(told.next().now_or_never().is_none(), "an old state is told");
    store.update_battery(battery(30)).await;
    let next = told.next().await.unwrap();
    assert_eq!((next.publication.revision, next.percentage), (4, 30));
}

/// A monitor that has stopped says so at once, and whatever comes after it, such as the
/// end of an action, does not claim that it is back.
#[tokio::test]
async fn a_failed_monitor_stays_failed() {
    let store = StateStore::default();
    store.update_battery(battery(42)).await;
    let mut told = store.feeds[BatteryChanged::NAME].listen();
    store
        .monitor_failed("battery", &[BatteryChanged::NAME], "panicked")
        .await;
    for percentage in [42, 43] {
        let Some(Change::Event(body)) = told.next().await else {
            panic!("no event");
        };
        let Event::State(state) = BatteryChanged::read_event(&body).unwrap() else {
            panic!("no state");
        };
        assert_eq!((state.available, state.percentage), (false, percentage));
        assert!(state.error.as_deref().unwrap().contains("panicked"));
        assert_eq!(state, store.published::<BatteryChanged>().await);
        store.update_battery(battery(43)).await;
    }
    assert!(!store.power_snapshot().await.battery.available);
}

/// A state that is larger than its stream may tell ends the watch, and says why.
#[tokio::test]
async fn a_state_that_is_too_large_ends_the_watch() {
    let store = StateStore::default();
    let mut told = store.feeds[BatteryChanged::NAME].listen();
    let error = Some("x".repeat(BatteryChanged::MOST_EVENT as usize));
    let large = BatteryState {
        error,
        ..battery(1)
    };
    store.update_battery(large).await;
    let Some(Change::Ended(body)) = told.next().await else {
        panic!("no end");
    };
    let ended = BatteryChanged::read_ended(&body).unwrap();
    assert_eq!(ended, Ended::Refused(Refused::Unknown(Unknown::TooLarge)));
}
