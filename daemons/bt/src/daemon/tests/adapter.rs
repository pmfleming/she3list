use super::TestBackend;
use crate::backend::BluetoothBackend;
use anyhow::Result;
use bt_api::{
    methods::UpdateAdapter,
    params::{AdapterOperation, AdapterUpdate},
    replies::{ErrorCode, Refusal, answer},
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

#[derive(Default)]
pub(super) struct Effects {
    calls: StdMutex<Vec<(String, AdapterOperation)>>,
    /// The name of the operation that fails.
    fail: Option<&'static str>,
    pub(super) fail_snapshot: bool,
    pub(super) panics: bool,
    block_once: AtomicBool,
    started: Notify,
    release: Notify,
}

impl Effects {
    pub(super) async fn apply(&self, key: &str, operation: &AdapterOperation) -> Result<()> {
        assert!(!self.panics, "made up");
        self.calls
            .lock()
            .unwrap()
            .push((key.into(), operation.clone()));
        if self.block_once.swap(false, Ordering::SeqCst) {
            self.started.notify_one();
            self.release.notified().await;
        }
        if self.fail == Some(operation.name()) {
            anyhow::bail!("write acknowledgement lost");
        }
        Ok(())
    }
}

fn backend(effects: &Arc<Effects>) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        complete: true,
        fail_scan_stop: false,
        scanning: Arc::new(StdMutex::new(Vec::new())),
        adapter: Some(Arc::clone(effects)),
    })
}

/// What a caller gets for a patch.
pub(super) async fn update(backend: Arc<dyn BluetoothBackend>, params: Value) -> Value {
    let reply = match serde_json::from_value::<AdapterUpdate>(params) {
        Ok(params) => crate::api::adapter::update(backend, &Default::default(), params).await,
        Err(error) => Err(Refusal::new(ErrorCode::ValidationError, error.to_string())),
    };
    answer(reply.map(UpdateAdapter::reply))
}

const ALIAS: &str = "set-alias";
const DISCOVERABLE_TIMEOUT: &str = "set-discoverable-timeout";
const PAIRABLE_TIMEOUT: &str = "set-pairable-timeout";

fn patch(key: &str) -> Value {
    json!({"key": key, "changes": {"pairable_timeout": 0, "alias": "Computer", "discoverable_timeout": 120}})
}

#[tokio::test]
async fn batches_validate_before_writing_and_report_partial_outcomes() {
    let effects = Arc::new(Effects::default());
    for params in [
        json!({"key": "", "changes": {"alias": "ok"}}),
        json!({"key": "a", "changes": {}}),
        json!({"key": "a", "changes": {"alias": null}}),
        json!({"key": "a", "changes": {"alias": "ok", "pairable_timeout": -1}}),
        json!({"key": "a", "changes": {"alias": "ok", "pairable_timeout": 4294967296_u64}}),
        json!({"key": "a", "changes": {"alias": "ok"}, "unknown": true}),
    ] {
        let response = update(backend(&effects), params).await;
        assert_eq!(response["error"]["code"], "validation-error");
        assert!(effects.calls.lock().unwrap().is_empty());
    }
    for (fail, states, attempted) in [
        (None, ["applied"; 3], 3),
        (
            Some(ALIAS),
            ["unknown", "not-attempted", "not-attempted"],
            1,
        ),
        (
            Some(DISCOVERABLE_TIMEOUT),
            ["applied", "unknown", "not-attempted"],
            2,
        ),
        (Some(PAIRABLE_TIMEOUT), ["applied", "applied", "unknown"], 3),
    ] {
        for fail_snapshot in [false, true] {
            let effects = Arc::new(Effects {
                fail,
                fail_snapshot,
                ..Default::default()
            });
            let response = update(backend(&effects), patch("adapter-opaque")).await;
            assert_eq!(response["ok"], true); // terminal result, NOT atomic success
            let batch = &response["data"]["adapter_batch"];
            assert_eq!(batch["key"], "adapter-opaque");
            assert_eq!(batch["snapshot_error"].is_object(), fail_snapshot);
            assert_eq!(response["data"]["snapshot"].is_object(), !fail_snapshot);
            let expected = [
                ("alias", json!("Computer")),
                ("discoverable_timeout", json!(120)),
                ("pairable_timeout", json!(0)),
            ];
            assert_eq!(batch["outcomes"].as_array().unwrap().len(), expected.len());
            for (i, (field, value)) in expected.iter().enumerate() {
                let outcome = &batch["outcomes"][i];
                assert_eq!(outcome["field"], *field);
                assert_eq!(&outcome["value"], value);
                assert_eq!(outcome["state"], states[i]);
                assert_eq!(outcome["error"].is_object(), states[i] == "unknown");
            }
            assert_eq!(effects.calls.lock().unwrap().len(), attempted);
            if fail == Some(DISCOVERABLE_TIMEOUT) && fail_snapshot {
                assert_batch_fixture(&response);
            }
        }
    }
    // A one-field save stays one field; the daemon never invents other changes.
    let effects = Arc::new(Effects::default());
    let one = json!({"key":"one", "changes":{"pairable_timeout":u32::MAX}});
    let response = update(backend(&effects), one).await;
    assert_eq!(
        response["data"]["adapter_batch"]["outcomes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let timeout = u32::MAX.into();
    assert_eq!(
        effects.calls.lock().unwrap()[0].1,
        AdapterOperation::SetPairableTimeout { timeout }
    );
}

fn assert_batch_fixture(response: &Value) {
    let mut fixture = crate::daemon::contract_fixture().unwrap();
    if std::env::var_os("BT_DAEMON_UPDATE_CONTRACT_FIXTURE").is_some() {
        fixture["adapter_update"] = response.clone();
        fixture["registry"] = bt_api::registry();
        std::fs::write(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../api/bt/test_support/bt-api-v1.json"
            ),
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
        return;
    }
    assert_eq!(&fixture["adapter_update"], response);
}

#[tokio::test]
async fn submitted_batches_survive_waiter_abort_and_serialize_per_adapter() {
    let effects = Arc::new(Effects {
        block_once: AtomicBool::new(true),
        ..Default::default()
    });
    let waiter = tokio::spawn(update(backend(&effects), patch("captured")));
    tokio::time::timeout(Duration::from_secs(2), effects.started.notified())
        .await
        .unwrap();
    assert!(crate::task::device_gate("captured").try_lock().is_ok());
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    let waiting = tokio::spawn(update(backend(&effects), patch("captured")));
    // A different adapter can complete while the first batch owns its gate.
    let other = tokio::time::timeout(
        Duration::from_secs(2),
        update(backend(&effects), patch("other")),
    )
    .await
    .unwrap();
    assert_eq!(other["ok"], true);
    assert!(!waiting.is_finished());
    assert_eq!(
        effects
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, _)| key == "captured")
            .count(),
        1
    );
    effects.release.notify_one();
    let result = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result["ok"], true);
    let calls = effects.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|(key, _)| key == "captured")
            .map(|(_, operation)| operation.name())
            .collect::<Vec<_>>(),
        [
            ALIAS,
            DISCOVERABLE_TIMEOUT,
            PAIRABLE_TIMEOUT,
            ALIAS,
            DISCOVERABLE_TIMEOUT,
            PAIRABLE_TIMEOUT,
        ]
    );
}
