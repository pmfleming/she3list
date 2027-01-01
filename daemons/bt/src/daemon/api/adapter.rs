//! Submitted adapter patches: deterministic, stop-on-error, never atomic or replayed.
use std::sync::Arc;

use bt_api::{
    bluetooth::{AdapterUpdated, After, Outcome, OutcomeState},
    params::{AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate},
    refusals::Trouble,
};
use shelllist_daemon_core::socket::{Answer, Never, Refused, Unknown};
use shelllist_daemon_tokio::frames::{new_ticket, refusal};

use crate::{
    backend::{BluetoothBackend, after, fault},
    task::Stopping,
};

/// Does `work` to its end, also when its caller does not wait for that any more: a setter
/// that BlueZ has got may still take effect. Only the end of the daemon breaks it off.
///
/// # Errors
/// It broke off, and nobody knows how far it came.
async fn to_the_end<T: Send + 'static, E>(
    stopping: &Stopping,
    work: impl Future<Output = T> + Send + 'static,
) -> Answer<T, E> {
    let stopping = stopping.clone();
    let worker = tokio::spawn(async move { stopping.unless(work).await });
    match worker.await {
        Ok(done) => done.ok_or(Refused::Unknown(Unknown::Unconfirmed)),
        Err(error) => {
            let ticket = new_ticket();
            tracing::error!(ticket, %error, "a change of an adapter broke off");
            Err(Refused::Unknown(Unknown::Broke { ticket }))
        }
    }
}

/// The settings in the order in which they are written.
fn writes(changes: AdapterChanges) -> impl Iterator<Item = AdapterOperation> {
    let AdapterChanges {
        alias,
        discoverable_timeout,
        pairable_timeout,
    } = changes;
    let writes = [
        alias.map(AdapterOperation::SetAlias),
        discoverable_timeout.map(AdapterOperation::SetDiscoverableTimeout),
        pairable_timeout.map(AdapterOperation::SetPairableTimeout),
    ];
    writes.into_iter().flatten()
}

pub(in crate::daemon) async fn update(
    backend: Arc<dyn BluetoothBackend>,
    stopping: &Stopping,
    AdapterUpdate { key, changes }: AdapterUpdate,
) -> Answer<AdapterUpdated, Never> {
    to_the_end(stopping, async move {
        let gate = crate::task::adapter_gate(&key);
        let _exclusive = gate.lock().await;
        let mut outcomes = Vec::new();
        let mut stopped = false;
        for setting in writes(changes) {
            let mut state = OutcomeState::NotAttempted;
            if !stopped {
                state = OutcomeState::Applied;
                if let Err(error) = backend.adapter_operation(&key, &setting).await {
                    tracing::warn!(adapter_key = %key, %error, "adapter batch stopped with an uncertain write outcome");
                    // Even an early failure is uncertain: Err does not prove that a
                    // dispatched setter had no effect. Never retry or roll back.
                    state = OutcomeState::Unknown(fault(error));
                    stopped = true;
                }
            }
            outcomes.push(Outcome { setting, state });
        }
        let after = after(backend.snapshot().await);
        AdapterUpdated { outcomes, after }
    })
    .await
}

/// One setting. It takes its turn with the patches.
pub(in crate::daemon) async fn single(
    backend: Arc<dyn BluetoothBackend>,
    stopping: &Stopping,
    AdapterOperationParams { key, operation }: AdapterOperationParams,
) -> Answer<After, Trouble> {
    to_the_end(stopping, async move {
        let gate = crate::task::adapter_gate(&key);
        let _exclusive = gate.lock().await;
        backend.adapter_operation(&key, &operation).await?;
        anyhow::Ok(after(backend.snapshot().await))
    })
    .await?
    .map_err(refusal)
}
