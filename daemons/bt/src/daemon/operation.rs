use std::{sync::Arc, time::Duration};

use bt_api::{
    MAX_ENDED_OPERATIONS, OPERATION_RETENTION_SECONDS,
    model::Snapshot,
    params::{DeviceOperation, DeviceOperationParams},
    replies::{ErrorCode, Refusal, Reply, success},
    requests::{OperationEvent, Operations, event, stage},
};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    OperationAdmissionError, OperationLimits, OwnedOperations, RecentResults,
};
use tokio::{
    sync::{Mutex, broadcast, oneshot},
    task::JoinHandle,
};

use crate::{
    api::{self, Answer},
    backend::BluetoothBackend,
    task::{Finishing, Stopping},
};

#[cfg(test)]
mod tests;

const TERMINAL_RETENTION: Duration = Duration::from_secs(OPERATION_RETENTION_SECONDS);
/// How long the end of the daemon waits for operations that are being cancelled. They are
/// told to end, and need no answer for it.
const STOP_LIMIT: Duration = Duration::from_secs(1);
const MAX_REVISION: u64 = (1_u64 << 53) - 1;

/// How far an operation is, and whose it is. Only its caller is told.
#[derive(Clone)]
pub(super) struct Update {
    owner: Option<String>,
    pub(super) event: OperationEvent,
}

impl Update {
    // Never-reused IDs and exact per-operation revisions, not delivery counters.
    fn queued(
        request_id: String,
        device_key: String,
        operation: &'static str,
        owner: Option<String>,
    ) -> Self {
        let event = OperationEvent {
            event: event::QUEUED.into(),
            request_id,
            revision: 1,
            device_key,
            operation: operation.into(),
            state: stage::QUEUED.into(),
            stage: stage::QUEUED.into(),
            snapshot: None,
            error: None,
        };
        Self { owner, event }
    }

    pub(super) fn visible_to(&self, owner: Option<&str>) -> bool {
        self.owner.as_deref() == owner
    }

    fn set_state(&mut self, name: &'static str, state: &'static str) {
        self.event.revision += 1;
        self.event.event = name.into();
        self.event.state = state.into();
        self.event.stage = state.into();
    }

    fn progress(&mut self, stage: &'static str) {
        self.set_state(event::PROGRESS, stage::RUNNING);
        self.event.stage = stage.into();
    }

    fn finished(mut self, result: anyhow::Result<Snapshot>) -> Self {
        let terminal = match result {
            Ok(snapshot) => {
                self.event.snapshot = Some(Arc::new(snapshot));
                event::COMPLETED
            }
            Err(error) => {
                self.event.error = Some(api::failure(&error));
                event::FAILED
            }
        };
        self.set_state(terminal, terminal);
        self
    }
}

struct OperationTask {
    handle: Option<JoinHandle<()>>,
    update: Update,
}

struct OperationState {
    active: OwnedOperations<OperationTask>,
    recent: RecentResults<Update>,
}

pub(super) struct OperationCoordinator {
    backend: Arc<dyn BluetoothBackend>,
    // Active -> retained terminal and publication are one critical section.
    state: Mutex<OperationState>,
    events: broadcast::Sender<Update>,
    cancellations: Finishing,
    stopping: Stopping,
}

fn unavailable(error: OperationAdmissionError) -> Refusal {
    Refusal::new(ErrorCode::OperationUnavailable, error.to_string())
}

impl OperationCoordinator {
    pub(super) fn new(backend: Arc<dyn BluetoothBackend>, stopping: Stopping) -> Arc<Self> {
        let (events, _) = broadcast::channel(32);
        Arc::new(Self {
            backend,
            state: Mutex::new(OperationState {
                active: OwnedOperations::new(OperationLimits {
                    total: 256,
                    per_owner: 64,
                }),
                recent: RecentResults::new(MAX_ENDED_OPERATIONS, Some(TERMINAL_RETENTION)),
            }),
            events,
            cancellations: Finishing::default(),
            stopping,
        })
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<Update> {
        self.events.subscribe()
    }

    #[cfg(test)]
    pub(super) async fn counts(&self) -> (usize, usize) {
        let mut state = self.state.lock().await;
        (state.active.iter().count(), state.recent.values().count())
    }

    pub(super) async fn snapshot(&self, owner: Option<&str>) -> Operations {
        let mut state = self.state.lock().await;
        let OperationState { active, recent } = &mut *state;
        let owned = |update: &&Update| update.visible_to(owner);
        let event = |update: &Update| update.event.clone();
        Operations {
            active: active
                .iter()
                .map(|(_, task)| &task.value.update)
                .filter(owned)
                .map(event)
                .collect(),
            recent: recent.values().filter(owned).map(event).collect(),
        }
    }

    pub(super) async fn status(
        &self,
        request_id: &str,
        owner: Option<&str>,
    ) -> Answer<OperationEvent> {
        let mut state = self.state.lock().await;
        let OperationState { active, recent } = &mut *state;
        let update = active
            .get_owned(request_id, owner)
            .map(|task| &task.update)
            .or_else(|| recent.get_owned(request_id, owner));
        update.map(|update| update.event.clone()).ok_or_else(|| {
            Refusal::new(
                ErrorCode::RequestNotFound,
                "No retained operation for this caller",
            )
        })
    }

    pub(super) async fn start_owned(
        self: &Arc<Self>,
        params: DeviceOperationParams,
        owner: Option<String>,
    ) -> Answer<OperationEvent> {
        let DeviceOperationParams {
            key: device_key,
            operation,
        } = params;
        let mut state = self.state.lock().await;
        state.active.admit(owner.as_deref()).map_err(unavailable)?;
        if state
            .active
            .iter()
            .any(|(_, task)| task.value.update.event.device_key == device_key)
        {
            return Err(Refusal::new(
                ErrorCode::DeviceBusy,
                "Device already has an active operation",
            ));
        }
        let request_id = format!("operation-{}", uuid::Uuid::new_v4());
        tracing::info!(%request_id, %device_key, %operation, "Bluetooth device operation queued");
        let queued = Update::queued(
            request_id.clone(),
            device_key,
            operation.name(),
            owner.clone(),
        );
        let receipt = queued.event.clone();
        let execution = Arc::clone(self);
        let task_event = queued.event.clone();
        let (start_sender, start_receiver) = oneshot::channel();
        let handle = crate::task::spawn("device-operation", async move {
            execution.run(task_event, operation, start_receiver).await;
        });
        let abort = handle.abort_handle();
        if let Err(error) = state.active.insert(
            request_id,
            owner,
            OperationTask {
                handle: Some(handle),
                update: queued,
            },
        ) {
            abort.abort();
            return Err(unavailable(error));
        }
        drop(state);
        let _ = start_sender.send(());
        Ok(receipt)
    }

    pub(super) async fn cancel_owned(
        self: &Arc<Self>,
        request_id: &str,
        owner: Option<&str>,
    ) -> bool {
        let mut state = self.state.lock().await;
        let Some(task) = state
            .active
            .get_mut(request_id)
            .filter(|task| task.update.visible_to(owner))
        else {
            return false;
        };
        let Some(handle) = task.handle.take() else {
            return true; // Cancellation already owns the worker's terminal claim.
        };
        handle.abort();
        // Keep the active entry/admission until the worker actually stops. The
        // reaper is independent of the Cancel RPC future: losing that reply or
        // dropping its waiter cannot create a missing-outcome/admission hole.
        let coordinator = Arc::clone(self);
        let id = request_id.to_owned();
        let (finished, stopped) = oneshot::channel();
        self.cancellations.spawn(async move {
            let _ = handle.await;
            let mut state = coordinator.state.lock().await;
            if let Some(task) = state.active.claim(&id) {
                tracing::info!(request_id = %id, "Bluetooth device operation cancelled; effects are not rolled back");
                let mut update = task.value.update;
                update.set_state(event::CANCELLED, event::CANCELLED);
                coordinator.retain_terminal(&mut state, update);
            }
            let _ = finished.send(());
        });
        drop(state);
        let _ = stopped.await;
        true
    }

    pub(super) async fn cancel_owner(self: &Arc<Self>, owner: &str) {
        let ids = self
            .state
            .lock()
            .await
            .active
            .iter()
            .filter(|(_, entry)| entry.owner.as_deref() == Some(owner))
            .map(|(id, _)| id.to_owned())
            .collect::<Vec<_>>();
        for id in ids {
            self.cancel_owned(&id, Some(owner)).await;
        }
    }

    /// Ends the operations that still run, without a word to their callers.
    pub(super) async fn shutdown(&self) {
        let running = {
            let mut state = self.state.lock().await;
            let ids: Vec<_> = state.active.iter().map(|(id, _)| id.to_owned()).collect();
            ids.iter()
                .filter_map(|id| state.active.get_mut(id)?.handle.take())
                .collect::<Vec<_>>()
        };
        for handle in running {
            handle.abort();
            let _ = handle.await;
        }
        self.cancellations.finish(STOP_LIMIT).await;
    }

    fn retain_terminal(&self, state: &mut OperationState, update: Update) {
        state.recent.record(
            update.event.request_id.clone(),
            update.owner.clone(),
            update.clone(),
        );
        let _ = self.events.send(update);
    }

    async fn run(
        self: Arc<Self>,
        event: OperationEvent,
        operation: DeviceOperation,
        start: oneshot::Receiver<()>,
    ) {
        if start.await.is_err() || !self.publish_started(&event).await {
            return;
        }
        let progress = self.progress_reporter(&event);
        let result = crate::task::catch(
            "Bluetooth backend device operation",
            self.backend
                .device_operation(&event.device_key, &operation, progress),
        );
        // Without a word to the caller, and without the next step of the operation.
        let Some(result) = self.stopping.unless(result).await else {
            return;
        };
        log_operation_result(&event.request_id, &result);
        let mut state = self.state.lock().await;
        if let Some(task) = state.active.claim(&event.request_id) {
            self.retain_terminal(&mut state, task.value.update.finished(result));
        }
    }

    async fn publish_started(&self, event: &OperationEvent) -> bool {
        let mut state = self.state.lock().await;
        let Some(task) = state.active.get_mut(&event.request_id) else {
            return false;
        };
        task.update.set_state(event::STARTED, stage::RUNNING);
        let _ = self.events.send(task.update.clone());
        true
    }

    fn progress_reporter(
        self: &Arc<Self>,
        event: &OperationEvent,
    ) -> Arc<dyn Fn(&'static str) + Send + Sync> {
        let id = event.request_id.clone();
        let coordinator = Arc::clone(self);
        Arc::new(move |stage| {
            if let Ok(mut state) = coordinator.state.try_lock()
                && let Some(task) = state.active.get_mut(&id)
                // Reserve the final exact revision for a terminal transition.
                && task.handle.is_some()
                && task.update.event.revision < MAX_REVISION - 1
            {
                task.update.progress(stage);
                let _ = coordinator.events.send(task.update.clone());
            }
        })
    }
}

fn log_operation_result(request_id: &str, result: &anyhow::Result<Snapshot>) {
    match result {
        Ok(_) => tracing::info!(%request_id, "Bluetooth device operation completed"),
        Err(error) => {
            tracing::warn!(%request_id, %error, error_chain = %format!("{error:#}"), "Bluetooth device operation failed")
        }
    }
}

// Same constructors as receipts/status/events; fixed opaque ID only for offline evidence.
pub(super) fn ordering_fixture() -> Value {
    let queued = Update::queued(
        "fixture-operation".into(),
        "device-opaque".into(),
        "connect",
        Some("fixture-owner".into()),
    );
    let mut started = queued.clone();
    started.set_state(event::STARTED, stage::RUNNING);
    let mut progress = started.clone();
    progress.progress(stage::CONNECTING);
    let completed = progress.clone().finished(Ok(Snapshot::default()));
    let failed = progress
        .clone()
        .finished(Err(anyhow::anyhow!("fixture failure")));
    let mut cancelled = progress.clone();
    cancelled.set_state(event::CANCELLED, event::CANCELLED);
    let status = success(Reply::Status {
        operation_status: completed.event.clone(),
    });
    json!({
        "queued": queued.event, "started": started.event, "progress": progress.event,
        "completed": completed.event, "failed": failed.event, "cancelled": cancelled.event,
        "status": status,
    })
}
