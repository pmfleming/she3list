use std::sync::{Arc, Mutex as StdMutex};

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, watch};

use bt_api::{
    model::{Adapter, Snapshot},
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange, Param},
    replies::answer,
    requests::ScanEvent,
};

use crate::{
    backend::{BluetoothBackend, ObexRemote, ObexTarget, OperationProgress},
    identity::DeviceIdentityRegistry,
    pairing::PairingBroker,
};

use super::{
    BluetoothDaemon, ObexCoordinator, OperationCoordinator, ScanCoordinator, SharedSnapshot,
    operation::Update,
};

mod adapter;
mod forced;
mod routing;
mod socket;

type ScanningCalls = Arc<StdMutex<Vec<(Option<String>, bool)>>>;

struct TestBackend {
    complete: bool,
    fail_scan_stop: bool,
    scanning: ScanningCalls,
    adapter: Option<Arc<adapter::Effects>>,
}

#[async_trait]
impl BluetoothBackend for TestBackend {
    fn subscribe_changes(&self) -> broadcast::Receiver<()> {
        broadcast::channel(1).1
    }

    async fn snapshot(&self) -> Result<Snapshot> {
        if self
            .adapter
            .as_ref()
            .is_some_and(|effects| effects.fail_snapshot)
        {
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
            devices: vec![],
            ..Snapshot::default()
        })
    }

    async fn set_powered(&self, _: Option<&str>, _: bool) -> Result<Snapshot> {
        self.snapshot().await
    }

    async fn set_scanning(&self, adapter: Option<&str>, enabled: bool) -> Result<Snapshot> {
        self.scanning
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((adapter.map(str::to_string), enabled));
        if !enabled && self.fail_scan_stop {
            anyhow::bail!("simulated scan stop failure");
        }
        self.snapshot().await
    }

    async fn adapter_operation(&self, key: &str, operation: &AdapterOperation) -> Result<()> {
        if let Some(effects) = &self.adapter {
            effects.apply(key, operation).await?;
        }
        Ok(())
    }

    async fn update_management(&self, _: &Param<ManagementChange>) -> Result<Snapshot> {
        self.snapshot().await
    }

    async fn update_device_policy(
        &self,
        key: &str,
        change: &Param<DevicePolicyChange>,
    ) -> Result<Snapshot> {
        // The key of the device must not count as a setting.
        crate::management::ManagementStore::in_memory().update_device_policy(key, change)?;
        self.snapshot().await
    }

    async fn obex_target(&self, _: &str) -> Result<ObexTarget> {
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
        key: &str,
        _: &DeviceOperation,
        progress: OperationProgress,
    ) -> Result<Snapshot> {
        if key == "device-every-stage" {
            progress("powering-on");
            progress("waiting-for-audio");
        }
        progress("connecting");
        if self.complete {
            self.snapshot().await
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

pub(super) fn test_backend(
    complete: bool,
    fail_scan_stop: bool,
    scanning: ScanningCalls,
) -> Arc<dyn BluetoothBackend> {
    Arc::new(TestBackend {
        complete,
        fail_scan_stop,
        scanning,
        adapter: None,
    })
}

fn daemon(
    complete: bool,
) -> (
    BluetoothDaemon,
    broadcast::Receiver<Update>,
    broadcast::Receiver<ScanEvent>,
) {
    let backend = test_backend(complete, false, Arc::new(StdMutex::new(Vec::new())));
    let operations = OperationCoordinator::new(Arc::clone(&backend), Default::default());
    let receiver = operations.subscribe();
    let scans = ScanCoordinator::new(Arc::clone(&backend));
    let scan_receiver = scans.subscribe();
    let obex = ObexCoordinator::new(
        Arc::clone(&backend),
        &crate::Config::default(),
        Default::default(),
    );
    let (snapshots, _) = watch::channel(super::Published::new(SharedSnapshot::Available(
        Arc::new(Snapshot::default()),
    )));
    let (audio_snapshots, _) = watch::channel(super::Published::new(Ok(Vec::new())));
    (
        BluetoothDaemon {
            boundary: shelllist_daemon_tokio::ServiceBoundary::new(bt_api::API),
            backend,
            pairing: PairingBroker::new(DeviceIdentityRegistry::in_memory()),
            subscriptions: Arc::new(shelllist_daemon_tokio::OwnedTaskRegistry::default()),
            scan_owner_watches: Arc::new(Mutex::new(Default::default())),
            tasks: Arc::new(shelllist_daemon_tokio::TaskGroup::default()),
            operations,
            scans,
            snapshots,
            audio_snapshots,
            obex,
            stopping: Default::default(),
            leaving: Default::default(),
        },
        receiver,
        scan_receiver,
    )
}

/// What the caller `:owner` gets.
async fn start_operation(daemon: &BluetoothDaemon, operation: &str) -> Value {
    let params = json!({ "key": "device-opaque", "operation": operation });
    daemon
        .dispatch_call("bluetooth.device.operation", params, Some(":owner"), None)
        .await
}

async fn scan(scans: &ScanCoordinator, params: Value, owner: &str) -> Value {
    let params = serde_json::from_value(params).unwrap();
    answer(scans.start(params, owner).await.map(Into::into))
}

async fn stop(scans: &ScanCoordinator, request_id: Option<&str>) -> Value {
    answer(scans.stop(request_id).await.map(Into::into))
}

async fn start_scan(scans: &ScanCoordinator, adapter: &str, timeout_ms: u64) -> Value {
    let params = json!({"adapter_key": adapter, "enabled": true, "timeout_ms": timeout_ms});
    scan(scans, params, ":test-owner").await
}

fn stopped_calls(scanning: &ScanningCalls) -> Vec<(Option<String>, bool)> {
    scanning
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .filter(|(_, enabled)| !enabled)
        .cloned()
        .collect()
}

#[tokio::test]
async fn operation_completion_and_cancellation_publish_one_recoverable_terminal_result() {
    for cancel_first in [false, true] {
        let (daemon, mut events, _) = daemon(!cancel_first);
        let response = start_operation(&daemon, "connect").await;
        let id = response["data"]["operation"]["request_id"]
            .as_str()
            .unwrap();
        assert_eq!(response["data"]["operation"]["state"], "queued");
        let denied: Value =
            serde_json::from_str(&daemon.cancel_owned(id, Some(":other")).await).unwrap();
        assert_eq!(denied["error"]["code"], "request-not-found");
        let cancelled = if cancel_first {
            let conflicting = start_operation(&daemon, "remove").await;
            assert_eq!(conflicting["error"]["code"], "device-busy");
            let response: Value =
                serde_json::from_str(&daemon.cancel_owned(id, Some(":owner")).await).unwrap();
            assert_eq!(response["data"]["kind"], "operation");
            true
        } else {
            false
        };
        let expected = if cancelled { "cancelled" } else { "completed" };
        let mut sequence = Vec::new();
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
                .await
                .unwrap()
                .unwrap()
                .event;
            assert_eq!(event.request_id, id);
            assert!(["started", "progress", expected].contains(&&*event.event));
            let terminal = event.event == expected;
            sequence.push(event);
            if terminal {
                break;
            }
        }
        if !cancelled {
            assert_eq!(
                sequence
                    .iter()
                    .map(|event| &*event.event)
                    .collect::<Vec<_>>(),
                ["started", "progress", "completed"]
            );
            assert_eq!(sequence[1].stage, "connecting");
        }
        tokio::task::yield_now().await;
        assert!(
            events.try_recv().is_err(),
            "no progress or duplicate terminal event after {}",
            expected
        );
        assert!(!daemon.operations.cancel_owned(id, Some(":owner")).await);
        let response = daemon
            .dispatch_call(
                "bluetooth.requests.snapshot",
                json!({}),
                Some(":owner"),
                None,
            )
            .await;
        let recovered = &response["data"]["requests"]["operations"];
        assert_eq!(recovered["active"], json!([]));
        assert_eq!(recovered["recent"].as_array().unwrap().len(), 1);
        assert_eq!(recovered["recent"][0]["request_id"], id);
        assert_eq!(recovered["recent"][0]["event"], expected);
        assert_eq!(
            recovered["recent"][0],
            serde_json::to_value(sequence.last().unwrap()).unwrap()
        );
        assert_eq!(
            start_operation(&daemon, "connect").await["ok"],
            true,
            "completion and cancellation both release the device"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn lease_expiry_and_owner_loss_preserve_shared_adapters_until_the_last_stop() {
    for owner_lost in [false, true] {
        let scanning = Arc::new(StdMutex::new(Vec::new()));
        let scans = ScanCoordinator::new(test_backend(true, false, Arc::clone(&scanning)));
        let global = scan(&scans, json!({"timeout_ms": 1_000}), ":global").await;
        let targeted = start_scan(&scans, "adapter-1", 60_000).await;
        let mut events = scans.subscribe();
        if owner_lost {
            scans.stop_owner(":global").await;
        } else {
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(1_001)).await;
        }
        let terminal = events.recv().await.unwrap();
        assert_eq!(
            terminal.event,
            if owner_lost { "cancelled" } else { "completed" }
        );
        assert_eq!(terminal.request_id, global["data"]["scan"]["request_id"]);
        assert!(!scans.contains(&terminal.request_id).await);
        assert!(
            scans
                .contains(targeted["data"]["scan"]["request_id"].as_str().unwrap())
                .await
        );
        assert_eq!(
            stopped_calls(&scanning),
            [(Some("adapter-2".into()), false)]
        );

        scanning.lock().unwrap().clear();
        scan(&scans, json!({"timeout_ms": 60_000}), ":global").await;
        assert_eq!(
            stop(&scans, Some("missing")).await["error"]["code"],
            "request-not-found"
        );
        assert!(stopped_calls(&scanning).is_empty());
        assert_eq!(stop(&scans, None).await["ok"], true);
        assert_eq!(
            stopped_calls(&scanning),
            [
                (Some("adapter-1".into()), false),
                (Some("adapter-2".into()), false),
            ]
        );
        assert!(scans.snapshot().await.active.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn failed_scan_stop_is_reported_and_remains_retryable() {
    for timeout in [false, true] {
        let scanning = Arc::new(StdMutex::new(Vec::new()));
        let scans = ScanCoordinator::new(test_backend(true, true, Arc::clone(&scanning)));
        let response = start_scan(&scans, "adapter-1", if timeout { 1_000 } else { 60_000 }).await;
        let request_id = response["data"]["scan"]["request_id"].as_str().unwrap();
        let mut events = scans.subscribe();
        if timeout {
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(1_001)).await;
            let terminal = events.recv().await.unwrap();
            assert_eq!(terminal.request_id, request_id);
            assert_eq!((&*terminal.event, &*terminal.state), ("failed", "failed"));
            assert!(terminal.error.is_some());
            tokio::time::advance(std::time::Duration::from_secs(2)).await;
            tokio::task::yield_now().await;
            assert_eq!(stopped_calls(&scanning).len(), 2);
        } else {
            let stopped = stop(&scans, Some(request_id)).await;
            assert_eq!(stopped["error"]["code"], "scan-stop-failed");
        }
        assert!(scans.contains(request_id).await);
        assert!(
            events.try_recv().is_err(),
            "cleanup retries never publish another terminal"
        );
    }
}
