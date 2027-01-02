//! What is left of a hotspot, and what it is read from, in the corners that a caller over the
//! socket does not see.
use std::io::{Read as _, Seek as _};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use zbus::OwnedObjectPath;

use crate::error::{ErrorCode, ErrorOperation, ErrorReport};
use crate::nm::{ConnectionSettings, SETTINGS_PATH};
use crate::test_support::workflows::{FakeNm, Outcome, isolated};
use crate::variant::value_map;

/// It has this many profiles of hotspots, all volatile, and lets none of them go.
fn that_keeps_hotspots(count: usize) -> Result<FakeNm> {
    let fake = FakeNm::new([], false)?;
    fake.save_profiles(count)?;
    let wireless = value_map([("ssid", b"Example".to_vec().into()), ("mode", "ap".into())])?;
    let mut state = fake.state.lock().unwrap();
    state.settings = ConnectionSettings::from([("802-11-wireless".into(), wireless)]);
    state.persist = Some("volatile".into());
    state.keeps_profiles = true;
    drop(state);
    Ok(fake)
}

fn profile(number: usize) -> OwnedObjectPath {
    format!("{SETTINGS_PATH}/{number}").try_into().unwrap()
}

/// What `tried` gives, and the warnings of the journal from then.
fn warnings<T>(tried: impl FnOnce() -> T) -> Result<(T, Vec<String>)> {
    let mut file = tempfile::tempfile()?;
    let journal = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(Arc::new(file.try_clone()?))
        .finish();
    let given = tracing::subscriber::with_default(journal, tried);
    let mut log = String::new();
    file.rewind()?;
    file.read_to_string(&mut log)?;
    let warnings = log.lines().filter(|line| line.contains(" WARN "));
    Ok((given, warnings.map(str::to_owned).collect()))
}

#[test]
fn only_so_many_left_hotspots_are_remembered() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::only_so_many_left_hotspots_are_remembered"
        ),
        || {
            let fake = that_keeps_hotspots(50)?;
            let leave = |number| {
                // Twice, and it is one.
                for _ in 0..2 {
                    assert!(fake.nm.remove_own_hotspot(&profile(number)).is_err());
                }
            };
            let (_, warned) = warnings(|| (1..=32).for_each(leave))?;
            assert!(warned.is_empty(), "{warned:#?}");
            assert_eq!(fake.nm.left_hotspots().len(), 32);

            // All are still there, so the oldest is given up, and the journal has where it is.
            let (_, warned) = warnings(|| leave(33))?;
            let left = fake.nm.left_hotspots().clone();
            assert_eq!(left, (2..=33).map(profile).collect::<Vec<_>>());
            let first = format!("profile={}", profile(1));
            let names_it = |line: &String| line.split(' ').any(|word| word == first);
            assert!(
                warned.len() == 1 && warned.iter().all(names_it),
                "{warned:#?}"
            );

            // NetworkManager has taken most of them away by now.
            let kept = [profile(20), profile(30), profile(34)];
            fake.state.lock().unwrap().others = kept.to_vec();
            let (_, warned) = warnings(|| leave(34))?;
            assert!(warned.is_empty(), "{warned:#?}");
            assert_eq!(*fake.nm.left_hotspots(), kept);

            // To stop one tries them all, and keeps those that are refused again.
            fake.state.lock().unwrap().others = kept[1..].to_vec();
            assert!(fake.nm.stop_hotspot().is_err());
            assert_eq!(*fake.nm.left_hotspots(), kept[1..]);
            Ok(())
        },
    )
}

/// NetworkManager takes its time to answer, and who wants to remember another one does not wait.
#[test]
fn a_left_hotspot_can_be_remembered_while_others_are_tried() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::a_left_hotspot_can_be_remembered_while_others_are_tried"
        ),
        || {
            let fake = that_keeps_hotspots(3)?;
            for number in [1, 2] {
                assert!(fake.nm.remove_own_hotspot(&profile(number)).is_err());
            }
            fake.state.lock().unwrap().unanswered = Some(0);
            std::thread::scope(|scope| {
                let stopped = scope.spawn(|| fake.nm.stop_hotspot());
                let end = Instant::now() + Duration::from_secs(20);
                while fake.state.lock().unwrap().unanswered == Some(0) {
                    assert!(Instant::now() < end, "it asks nothing");
                    std::thread::sleep(Duration::from_millis(5));
                }
                let is_free = match fake.nm.left_hotspots.try_lock() {
                    Ok(mut left) => {
                        left.push(profile(3));
                        true
                    }
                    Err(_) => false,
                };
                fake.state.lock().unwrap().unanswered = None;
                assert!(stopped.join().unwrap().is_err());
                assert!(is_free, "the list is locked");
            });
            assert_eq!(*fake.nm.left_hotspots(), [1, 2, 3].map(profile));
            Ok(())
        },
    )
}

/// What cannot be read says nothing of whether there is a hotspot, and one that runs is not
/// told as none.
#[test]
fn a_hotspot_that_cannot_be_read_is_not_none() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::a_hotspot_that_cannot_be_read_is_not_none"
        ),
        || {
            let fake = that_keeps_hotspots(1)?;
            {
                let mut state = fake.state.lock().unwrap();
                (state.hotspot, state.current) = (true, Some(Outcome::Connected));
            }
            assert!(fake.nm.hotspot_status()?.active);
            let mut wrong = Vec::new();
            for hidden in ["Mode", "ActiveConnection", "Connection"] {
                fake.state.lock().unwrap().hides = Some(hidden);
                let status = fake.nm.hotspot_status().map(|status| status.active);
                let stopped = fake.nm.stop_hotspot().map(|stopped| stopped.status);
                for told in [status.map(|_| ()), stopped.map(|_| ())] {
                    let code = told.map_err(|error| {
                        ErrorReport::from_error(&error, ErrorOperation::HotspotOperation).code
                    });
                    if code != Err(ErrorCode::AuthorizationRequired) {
                        wrong.push(format!("{hidden}: {code:?}"));
                    }
                }
            }
            // A connection without a profile is none, and there is nothing else to ask.
            {
                let mut state = fake.state.lock().unwrap();
                (state.hides, state.names_no_profile, state.lists) = (None, true, 0);
            }
            assert!(!fake.nm.hotspot_status()?.active);
            let lists = fake.state.lock().unwrap().lists;
            if lists != 0 {
                wrong.push(format!("the profiles were listed {lists} times"));
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
            Ok(())
        },
    )
}
