//! The daemon with a backend that is made up. What needs BlueZ itself, or the socket, is in
//! `tests/`.
use std::sync::{
    Arc, Mutex as StdMutex,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::{broadcast, watch};

use bt_api::{
    bluetooth::After,
    model::{Adapter, Seen, Snapshot},
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange, StartScan},
    refusals::{Fault, NoRequest, NoScan, Trouble},
    requests::{Scan, ScanState, Stage},
};
use shelllist_daemon_core::socket::Refused;
use shelllist_daemon_tokio::frames::say;

use crate::{
    backend::{BluetoothBackend, ObexRemote, ObexTarget, OperationProgress},
    identity::DeviceIdentityRegistry,
    keyring::Keyring,
    pairing::PairingBroker,
};

use super::{BluetoothDaemon, scan::ScanCoordinator};

mod adapter;

/// Which adapter was told to search, or to stop.
pub(crate) type ScanningCalls = Arc<StdMutex<Vec<(Option<String>, bool)>>>;

/// What becomes of the way to a device that a file is for.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Target {
    #[default]
    Known,
    /// Something else is done with the device, and does not end.
    Waits,
    WaitsAndFails,
    Panics,
    WaitsAndPanics,
}

#[derive(Default)]
struct TestBackend {
    /// What is done with a device comes to an end.
    complete: bool,
    /// It holds its thread for so long, and cannot be stopped before that.
    works: std::time::Duration,
    fail_scan_stop: Arc<AtomicBool>,
    /// Why, if there is a word for it.
    scan_stop_says: Option<Trouble>,
    scan_stop_panics: bool,
    target: Target,
    scanning: ScanningCalls,
    adapter: Arc<adapter::Effects>,
}

#[async_trait]
impl BluetoothBackend for TestBackend {
    fn subscribe_changes(&self) -> broadcast::Receiver<()> {
        broadcast::channel(1).1
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        if self.adapter.fail_snapshot.load(Ordering::SeqCst) {
            anyhow::bail!("snapshot unavailable after write");
        }
        Ok(Snapshot {
            adapters: vec![
                test_adapter("adapter-1"),
                test_adapter("adapter-2"),
                Adapter {
                    powered: false,
                    ..test_adapter("adapter-off")
                },
                Adapter {
                    discovering: false,
                    ..test_adapter("adapter-idle")
                },
            ],
            ..Snapshot::default()
        })
    }

    async fn set_powered(&self, _: Option<&str>, _: bool) -> Result<After> {
        Ok(None)
    }

    async fn set_scanning(&self, adapter: Option<&str>, enabled: bool) -> Result<Snapshot> {
        let call = (adapter.map(str::to_string), enabled);
        self.scanning.lock().unwrap().push(call);
        if !enabled && self.fail_scan_stop.load(Ordering::SeqCst) {
            assert!(!self.scan_stop_panics, "a made-up panic");
            return Err(match self.scan_stop_says {
                Some(why) => say(why, "simulated scan stop failure"),
                None => anyhow::anyhow!("simulated scan stop failure"),
            });
        }
        self.snapshot().await
    }

    async fn adapter_operation(&self, key: &str, operation: &AdapterOperation) -> Result<()> {
        self.adapter.apply(key, operation).await
    }

    async fn update_management(&self, _: &ManagementChange) -> Result<After> {
        Ok(None)
    }

    async fn update_device_policy(&self, _: &str, _: &DevicePolicyChange) -> Result<After> {
        Ok(None)
    }

    async fn obex_target(&self, _: &str, waits: &(dyn Fn() + Send + Sync)) -> Result<ObexTarget> {
        if !matches!(self.target, Target::Known | Target::Panics) {
            waits();
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        match self.target {
            Target::Waits => std::future::pending().await,
            Target::WaitsAndFails => return Err(say(Trouble::NotThere, "a made-up end")),
            Target::Panics | Target::WaitsAndPanics => panic!("a made-up panic"),
            Target::Known => {}
        }
        Ok(ObexTarget {
            source: "00:00:00:00:00:00".into(),
            destination: "11:11:11:11:11:11".into(),
        })
    }

    async fn obex_remote(&self, _: &str, _: &str) -> Result<ObexRemote> {
        Ok(ObexRemote {
            device_key: "device-opaque".into(),
            name: "Test device".into(),
        })
    }

    async fn device_operation(
        &self,
        _: &str,
        _: &DeviceOperation,
        progress: OperationProgress,
    ) -> Result<After> {
        progress(Stage::Connecting);
        std::thread::sleep(self.works);
        if self.complete {
            self.snapshot().await.map(Some)
        } else {
            std::future::pending().await
        }
    }
}

fn test_adapter(key: &str) -> Adapter {
    Adapter {
        key: key.into(),
        name: key.into(),
        alias: key.into(),
        address_type: "public".into(),
        powered: true,
        discovering: true,
        pairable: true,
        ..Adapter::default()
    }
}

pub(crate) fn test_backend(
    complete: bool,
    fail_scan_stop: bool,
    scanning: ScanningCalls,
) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        complete,
        fail_scan_stop: Arc::new(fail_scan_stop.into()),
        scanning,
        ..Default::default()
    })
}

/// What is done with a device holds its thread for so long.
pub(super) fn stubborn_backend(works: std::time::Duration) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        works,
        ..Default::default()
    })
}

pub(crate) fn backend_with_target(target: Target) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        target,
        ..Default::default()
    })
}

async fn scan(
    scans: &ScanCoordinator,
    adapter: Option<&str>,
    timeout_ms: u64,
    owner: &str,
) -> Result<Scan, Refused<NoScan>> {
    let params = StartScan {
        adapter_key: adapter.map(str::to_owned),
        timeout_ms,
    };
    scans.start(params, owner, owner).await
}

fn stopped_calls(scanning: &ScanningCalls) -> Vec<(Option<String>, bool)> {
    let calls = scanning.lock().unwrap();
    calls.iter().filter(|it| !it.1).cloned().collect()
}

fn told_to_stop<const N: usize>(adapters: [&str; N]) -> Vec<(Option<String>, bool)> {
    adapters.map(|it| (Some(it.into()), false)).into()
}

fn going_on(scans: &ScanCoordinator) -> Vec<String> {
    let scans = scans.list().into_iter().filter(|it| !it.state.is_over());
    scans.map(|it| it.request_id).collect()
}

/// The last thing that is said of it. It fails if more could come.
async fn end_of(mut steps: watch::Receiver<Scan>) -> Scan {
    let over = steps.wait_for(|scan| scan.state.is_over());
    let over = tokio::time::timeout(std::time::Duration::from_secs(1), over);
    let over = over.await.expect("no end").unwrap().clone();
    assert!(steps.changed().await.is_err(), "it goes on after its end");
    over
}

const ELSEWHERE: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

/// An adapter searches as long as one search needs it, whether the time of another is up or
/// its caller has gone.
#[tokio::test(start_paused = true)]
async fn lease_expiry_and_owner_loss_preserve_shared_adapters_until_the_last_stop() {
    for owner_lost in [false, true] {
        let scanning = ScanningCalls::default();
        let scans = ScanCoordinator::new(test_backend(true, false, Arc::clone(&scanning)));
        let global = scan(&scans, None, 1_000, "global").await.unwrap();
        assert_eq!(global.state, ScanState::Searching);
        assert!(global.snapshot.is_some());
        let targeted = scan(&scans, Some("adapter-1"), 60_000, "one").await;
        let targeted = targeted.unwrap();
        let steps = scans.follow(&global.request_id, "global").unwrap();
        if owner_lost {
            scans.stop_owner("global").await;
        } else {
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(1_001)).await;
        }
        let terminal = end_of(steps).await;
        let expected = match owner_lost {
            true => ScanState::Cancelled,
            false => ScanState::Completed,
        };
        assert_eq!(terminal.state, expected);
        assert!(terminal.snapshot.is_some());
        // Whoever asks later is told the same, and only the one whose it was.
        let later = scans.follow(&global.request_id, "global").unwrap();
        assert_eq!(end_of(later).await, terminal);
        let others = scans.follow(&global.request_id, "one");
        assert_eq!(others.unwrap_err(), ELSEWHERE);
        assert!(!scans.contains(&global.request_id));
        assert!(scans.contains(&targeted.request_id));
        assert_eq!(stopped_calls(&scanning), told_to_stop(["adapter-2"]));

        scanning.lock().unwrap().clear();
        scan(&scans, None, 60_000, "one").await.unwrap();
        let missing = scans.stop(Some("missing"), "one").await;
        assert_eq!(missing.unwrap_err(), ELSEWHERE);
        assert!(stopped_calls(&scanning).is_empty());
        let ended = scans.stop(None, "one").await.unwrap();
        let ended = ended.scans;
        assert_eq!(ended.len(), 2);
        assert!(ended.iter().all(|it| it.state == ScanState::Cancelled));
        let both = told_to_stop(["adapter-1", "adapter-2"]);
        assert_eq!(stopped_calls(&scanning), both);
        assert!(going_on(&scans).is_empty());
    }
}

/// BlueZ does not end a search. Its caller is told once, and the daemon goes on trying.
#[tokio::test(start_paused = true)]
async fn failed_scan_stop_is_reported_and_remains_retryable() {
    for timeout in [false, true] {
        let (fail, scanning) = (Arc::new(AtomicBool::new(true)), ScanningCalls::default());
        let scans = ScanCoordinator::new(Arc::new(TestBackend {
            fail_scan_stop: Arc::clone(&fail),
            scanning: Arc::clone(&scanning),
            ..Default::default()
        }));
        let time = if timeout { 1_000 } else { 60_000 };
        let started = scan(&scans, Some("adapter-1"), time, "owner").await;
        let id = started.unwrap().request_id;
        let steps = scans.follow(&id, "owner").unwrap();
        if timeout {
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(1_001)).await;
            let terminal = end_of(steps).await;
            assert!(matches!(
                terminal.state,
                ScanState::Failed(Fault::Failed { .. })
            ));
            tokio::time::advance(std::time::Duration::from_secs(2)).await;
            tokio::task::yield_now().await;
            assert_eq!(stopped_calls(&scanning).len(), 2);
            assert!(scans.contains(&id));
            fail.store(false, Ordering::SeqCst);
            tokio::time::advance(std::time::Duration::from_secs(2)).await;
            tokio::task::yield_now().await;
            assert!(!scans.contains(&id), "BlueZ has ended it");
            // That it worked at last is no second end.
            let later = scans.follow(&id, "owner").unwrap();
            assert_eq!(end_of(later).await, terminal);
            assert_eq!(scans.list().last().unwrap().state, terminal.state);
        } else {
            let stopped = scans.stop(Some(&id), "owner").await;
            assert!(matches!(stopped, Err(Refused::Failed { .. })));
            assert!(scans.contains(&id));
            assert_eq!(going_on(&scans), std::slice::from_ref(&id));
            assert!(!steps.borrow().state.is_over());
            fail.store(false, Ordering::SeqCst);
            assert_eq!(scans.stop(Some(&id), "owner").await.unwrap().scans.len(), 1);
            assert_eq!(end_of(steps).await.state, ScanState::Cancelled);
        }
    }
}

/// Nobody waits for ever for the place of a search, whatever becomes of it.
#[tokio::test(start_paused = true)]
async fn every_end_of_a_search_gives_its_place_back() {
    let gone = |why| (Some(why), false, ScanState::Failed(Fault::Said(why)), 1);
    for (says, panics, timed_out, asked) in [
        gone(Trouble::NotThere),
        gone(Trouble::BluezAway),
        // It may go on, and so BlueZ is asked again, but not for ever.
        (None, false, ScanState::Searching, 10),
        (Some(Trouble::Late), false, ScanState::Searching, 10),
        (None, true, ScanState::Searching, 10),
    ] {
        let fails = asked > 1;
        for end in ["time", "stop", "caller"] {
            let scanning = ScanningCalls::default();
            let scans = ScanCoordinator::new(Arc::new(TestBackend {
                fail_scan_stop: Arc::new(true.into()),
                scan_stop_says: says,
                scan_stop_panics: panics,
                scanning: Arc::clone(&scanning),
                ..Default::default()
            }));
            let started = scan(&scans, Some("adapter-1"), 1_000, "owner").await;
            let id = started.unwrap().request_id;
            let steps = scans.follow(&id, "owner").unwrap();
            assert_eq!(scans.taken(), 1);
            let case = format!("{end}: {says:?}, {panics}");
            if end != "time" && !panics {
                if end == "stop" {
                    let stopped = scans.stop(Some(&id), "owner").await;
                    assert_eq!(stopped.is_err(), fails, "{case}: {stopped:?}");
                } else {
                    scans.stop_owner("owner").await;
                }
                assert_eq!(scans.taken(), usize::from(fails), "{case}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            assert_eq!(scans.taken(), 0, "{case}");
            assert!(!scans.contains(&id), "{case}");
            let how = end_of(steps).await.state;
            if fails {
                assert!(matches!(how, ScanState::Failed(_)), "{case}: {how:?}");
            } else if end == "time" {
                assert_eq!(how, timed_out, "{case}");
            } else {
                assert_eq!(how, ScanState::Cancelled, "{case}");
            }
            let first = usize::from(fails && end != "time" && !panics);
            assert_eq!(stopped_calls(&scanning).len(), asked + first, "{case}");
        }
    }
    // And one whose caller is content with it.
    let scans = ScanCoordinator::new(test_backend(true, false, Arc::default()));
    scan(&scans, None, 1_000, "owner").await.unwrap();
    scan(&scans, None, 60_000, "other").await.unwrap();
    assert_eq!(scans.taken(), 2);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(scans.taken(), 1);
    scans.stop(None, "other").await.unwrap();
    assert_eq!(scans.taken(), 0);
}

#[tokio::test]
async fn a_search_is_stopped_only_by_who_began_it() {
    let scanning = ScanningCalls::default();
    let scans = ScanCoordinator::new(test_backend(true, false, Arc::clone(&scanning)));
    for key in ["adapter-off", "adapter-idle", "adapter-missing"] {
        let refused = scan(&scans, Some(key), 60_000, "owner").await;
        assert_eq!(refused.unwrap_err(), Refused::Said(NoScan::NotSearching));
        assert!(scans.list().is_empty());
    }
    scanning.lock().unwrap().clear();
    let mut ids = Vec::new();
    for owner in ["other", "owner", "owner", "owner"] {
        let started = scan(&scans, None, 60_000, owner).await.unwrap();
        ids.push(started.request_id);
    }
    // Everybody sees them all.
    assert_eq!(going_on(&scans), ids);
    for (owner, id) in [
        ("owner", Some(&ids[0])),
        ("stranger", Some(&ids[1])),
        ("stranger", None),
    ] {
        let refused = scans.stop(id.map(String::as_str), owner).await;
        assert_eq!(refused.unwrap_err(), ELSEWHERE);
        assert_eq!(going_on(&scans), ids);
    }
    let one = scans.stop(Some(&ids[1]), "owner").await.unwrap();
    assert_eq!(one.scans[0].request_id, ids[1]);
    assert_eq!(going_on(&scans), [&*ids[0], &ids[2], &ids[3]]);

    let rest = scans.stop(None, "owner").await.unwrap();
    let rest: Vec<_> = rest.scans.into_iter().map(|it| it.request_id).collect();
    assert_eq!(rest, ids[2..]);
    assert_eq!(going_on(&scans), ids[..1]);
    assert!(stopped_calls(&scanning).is_empty());

    scans.stop(None, "other").await.unwrap();
    let both = told_to_stop(["adapter-1", "adapter-2"]);
    assert_eq!(stopped_calls(&scanning), both);
    assert!(going_on(&scans).is_empty());
}

/// Whoever asks and whoever watches have the same state, and its number grows by one when it
/// is another one.
#[tokio::test]
async fn a_read_and_an_event_are_the_same_state() {
    let effects = Arc::new(adapter::Effects::default());
    let backend = Arc::new(TestBackend {
        adapter: Arc::clone(&effects),
        ..Default::default()
    });
    let identities = DeviceIdentityRegistry::in_memory();
    let pairing = PairingBroker::new(Arc::clone(&identities));
    let keyring = Keyring::new(identities, tokio::sync::broadcast::channel(1).0);
    let config = crate::Config::default();
    let daemon = BluetoothDaemon::new(
        backend,
        pairing,
        Arc::new(keyring),
        &config,
        Default::default(),
    );
    let mut events = daemon.bluetooth.subscribe();
    assert_eq!(events.borrow_and_update().seen, Seen::Loading);

    for (fails, expected) in [(false, 2), (false, 2), (true, 3), (true, 3), (false, 4)] {
        effects.fail_snapshot.store(fails, Ordering::SeqCst);
        let before = daemon.bluetooth.borrow().revision;
        daemon.look().await;
        let now = daemon.bluetooth.borrow().clone();
        assert_eq!(now.revision, expected);
        assert_eq!(matches!(now.seen, Seen::Away), fails);
        assert_eq!(events.has_changed().unwrap(), now.revision != before);
        assert_eq!(*events.borrow_and_update(), now);
    }
}
