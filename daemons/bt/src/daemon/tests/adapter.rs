use super::TestBackend;
use crate::{backend::BluetoothBackend, daemon::api::adapter};
use anyhow::Result;
use bt_api::{
    bluetooth::{AdapterUpdated, OutcomeState},
    params::{AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate},
    refusals::{Fault, Trouble},
};
use shelllist_daemon_core::socket::{Answer, Never, Refused, Unknown};
use std::{
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

/// What was written, and what goes wrong with it.
#[derive(Default)]
pub(super) struct Effects {
    calls: StdMutex<Vec<(String, AdapterOperation)>>,
    fail: Option<AdapterOperation>,
    pub(super) fail_snapshot: AtomicBool,
    panics: bool,
    block_once: AtomicBool,
    started: Notify,
    release: Notify,
}

impl Effects {
    pub(super) async fn apply(&self, key: &str, operation: &AdapterOperation) -> Result<()> {
        assert!(!self.panics, "made up");
        let call = (key.into(), operation.clone());
        self.calls.lock().unwrap().push(call);
        if self.block_once.swap(false, Ordering::SeqCst) {
            self.started.notify_one();
            self.release.notified().await;
        }
        if self.fail.as_ref() == Some(operation) {
            anyhow::bail!("write acknowledgement lost");
        }
        Ok(())
    }

    fn written_to(&self, adapter: &str) -> Vec<AdapterOperation> {
        let calls = self.calls.lock().unwrap();
        let calls = calls.iter().filter(|(key, _)| key == adapter);
        calls.map(|(_, operation)| operation.clone()).collect()
    }
}

fn backend(effects: &Arc<Effects>) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        adapter: Arc::clone(effects),
        ..Default::default()
    })
}

async fn update(effects: &Arc<Effects>, patch: AdapterUpdate) -> Answer<AdapterUpdated, Never> {
    adapter::update(backend(effects), &Default::default(), patch).await
}

fn patch(key: &str) -> AdapterUpdate {
    AdapterUpdate {
        key: key.into(),
        changes: AdapterChanges {
            alias: Some("Computer".into()),
            discoverable_timeout: Some(120),
            pairable_timeout: Some(0),
        },
    }
}

/// The same, one after the other.
fn settings() -> [AdapterOperation; 3] {
    [
        AdapterOperation::SetAlias("Computer".into()),
        AdapterOperation::SetDiscoverableTimeout(120),
        AdapterOperation::SetPairableTimeout(0),
    ]
}

/// An answer is no success: it says what became of each setting, and nothing is written after
/// one whose end nobody knows.
#[tokio::test]
async fn a_batch_says_what_became_of_each_setting() {
    for failing in [None, Some(0), Some(1), Some(2)] {
        for fail_snapshot in [false, true] {
            let effects = Arc::new(Effects {
                fail: failing.map(|at: usize| settings()[at].clone()),
                fail_snapshot: fail_snapshot.into(),
                ..Default::default()
            });
            let updated = update(&effects, patch("adapter-opaque")).await.unwrap();
            assert_eq!(updated.after.is_none(), fail_snapshot);
            let written = failing.map_or(3, |at| at + 1);
            assert_eq!(effects.written_to("adapter-opaque"), settings()[..written]);
            assert_eq!(updated.outcomes.len(), 3);
            for (at, (outcome, setting)) in updated.outcomes.iter().zip(settings()).enumerate() {
                assert_eq!(outcome.setting, setting);
                let as_expected = match &outcome.state {
                    OutcomeState::Applied => failing.is_none_or(|failing| at < failing),
                    OutcomeState::Unknown(Fault::Failed { .. }) => failing == Some(at),
                    OutcomeState::NotAttempted => failing.is_some_and(|failing| at > failing),
                    OutcomeState::Unknown(Fault::Said(_)) => false,
                };
                assert!(as_expected, "{failing:?}: {outcome:?}");
            }
        }
    }
    // What was not asked for is not written.
    let effects = Arc::new(Effects::default());
    let one = AdapterUpdate {
        key: "one".into(),
        changes: AdapterChanges {
            pairable_timeout: Some(u32::MAX),
            ..Default::default()
        },
    };
    assert_eq!(update(&effects, one).await.unwrap().outcomes.len(), 1);
    let written = [AdapterOperation::SetPairableTimeout(u32::MAX)];
    assert_eq!(effects.written_to("one"), written);
}

#[tokio::test]
async fn submitted_batches_survive_waiter_abort_and_serialize_per_adapter() {
    let effects = Arc::new(Effects {
        block_once: true.into(),
        ..Default::default()
    });
    let send = |key| {
        let effects = Arc::clone(&effects);
        tokio::spawn(async move { update(&effects, patch(key)).await })
    };
    let soon = Duration::from_secs(2);
    let waiter = send("captured");
    let started = tokio::time::timeout(soon, effects.started.notified());
    started.await.unwrap();
    assert!(crate::task::device_gate("captured").try_lock().is_ok());
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    let waiting = send("captured");
    // A different adapter can complete while the first batch owns its gate.
    let other = tokio::time::timeout(soon, send("other")).await.unwrap();
    assert!(other.unwrap().is_ok());
    assert!(!waiting.is_finished());
    assert_eq!(effects.written_to("captured").len(), 1);
    effects.release.notify_one();
    let result = tokio::time::timeout(soon, waiting).await.unwrap();
    assert!(result.unwrap().is_ok());
    let both = [settings(), settings()].concat();
    assert_eq!(effects.written_to("captured"), both);
}

/// Whoever asked hears that nobody knows how far it came, and nothing that was panicked with.
#[tokio::test]
async fn a_change_that_breaks_off_has_an_unknown_end() {
    let effects = Arc::new(Effects {
        panics: true,
        ..Default::default()
    });
    let broke = update(&effects, patch("breaks")).await;
    let Err(Refused::Unknown(Unknown::Broke { .. })) = broke else {
        panic!("{broke:?}");
    };
    // The next one does not find the adapter taken.
    let next = async { update(&Arc::default(), patch("breaks")).await };
    let next = tokio::time::timeout(Duration::from_secs(2), next).await;
    assert!(next.expect("the adapter is taken").is_ok());
}

/// The daemon stops while BlueZ has the setting.
#[tokio::test]
async fn a_change_that_the_stop_breaks_off_is_not_confirmed() {
    let effects = Arc::new(Effects {
        block_once: true.into(),
        ..Default::default()
    });
    let stopping = crate::task::Stopping::default();
    let params = AdapterOperationParams {
        key: "stops".into(),
        operation: AdapterOperation::SetDiscoverable(true),
    };
    let changed = adapter::single(backend(&effects), &stopping, params);
    let (changed, ()) = tokio::join!(changed, async {
        effects.started.notified().await;
        stopping.begin();
    });
    let unconfirmed = Refused::<Trouble>::Unknown(Unknown::Unconfirmed);
    assert_eq!(changed.unwrap_err(), unconfirmed);
}
