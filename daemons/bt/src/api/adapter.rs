//! Submitted adapter patches: deterministic, stop-on-error, never atomic or replayed.
use std::sync::Arc;

use anyhow::{Context, Result};
use bt_api::{
    model::Snapshot,
    params::{AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate},
    replies::{AdapterBatch, AdapterReply, ErrorCode, Outcome, OutcomeState, Refusal, Setting},
};

use super::{Answer, failure};
use crate::backend::BluetoothBackend;

/// The settings in the order in which they are written.
fn writes(changes: AdapterChanges) -> Vec<(&'static str, Setting, AdapterOperation)> {
    let AdapterChanges {
        alias,
        discoverable_timeout,
        pairable_timeout,
    } = changes;
    let alias = alias.map(|alias| {
        let operation = AdapterOperation::SetAlias {
            alias: alias.clone().into(),
        };
        ("alias", Setting::Text(alias), operation)
    });
    let discoverable = discoverable_timeout.map(|timeout| {
        let operation = AdapterOperation::SetDiscoverableTimeout {
            timeout: timeout.into(),
        };
        ("discoverable_timeout", Setting::Number(timeout), operation)
    });
    let pairable = pairable_timeout.map(|timeout| {
        let operation = AdapterOperation::SetPairableTimeout {
            timeout: timeout.into(),
        };
        ("pairable_timeout", Setting::Number(timeout), operation)
    });
    [alias, discoverable, pairable]
        .into_iter()
        .flatten()
        .collect()
}

pub(crate) async fn update(
    backend: Arc<dyn BluetoothBackend>,
    AdapterUpdate { key, changes }: AdapterUpdate,
) -> Answer<AdapterReply> {
    // Dropping a transport waiter must not interrupt the sequence or release its
    // gate while an already-dispatched BlueZ setter may still be taking effect.
    let worker = tokio::spawn(async move {
        let gate = crate::task::adapter_gate(&key);
        let _exclusive = gate.lock().await;
        let mut outcomes = Vec::new();
        let mut stopped = false;
        for (field, value, operation) in writes(changes) {
            let mut outcome = Outcome {
                field: field.into(),
                value,
                state: OutcomeState::NotAttempted,
                error: None,
            };
            if !stopped {
                outcome.state = OutcomeState::Applied;
                if let Err(error) = backend.adapter_operation(&key, &operation).await {
                    tracing::warn!(adapter_key = %key, field, %error, "adapter batch stopped with an uncertain write outcome");
                    // Even an early failure is uncertain: Err does not prove that a
                    // dispatched setter had no effect. Never retry or roll back.
                    outcome.state = OutcomeState::Unknown;
                    outcome.error = Some(failure(&error));
                    stopped = true;
                }
            }
            outcomes.push(outcome);
        }
        let (snapshot, snapshot_error) = match backend.snapshot().await {
            Ok(snapshot) => (Some(Arc::new(snapshot)), None),
            Err(error) => (None, Some(failure(&error))),
        };
        AdapterReply {
            adapter_batch: AdapterBatch {
                key,
                outcomes,
                snapshot_error,
            },
            snapshot,
        }
    });
    worker.await.map_err(|error| {
        Refusal::new(
            ErrorCode::AdapterOutcomeUnknown,
            format!(
                "Adapter worker ended without an outcome; inspect settings before retrying: {error}"
            ),
        )
    })
}

/// One setting. It takes its turn with the patches, and keeps it even if the caller stops
/// waiting for the reply.
pub(crate) async fn single(
    backend: Arc<dyn BluetoothBackend>,
    AdapterOperationParams { key, operation }: AdapterOperationParams,
) -> Result<Snapshot> {
    tokio::spawn(async move {
        let gate = crate::task::adapter_gate(&key);
        let _exclusive = gate.lock().await;
        backend.adapter_operation(&key, &operation).await?;
        backend.snapshot().await
    })
    .await
    .context("adapter operation outcome unknown")?
}
