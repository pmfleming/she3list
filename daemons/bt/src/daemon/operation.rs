//! What is done with a device: one thing at a time for each, and each for the connection that
//! began it.
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use bt_api::{
    MAX_ENDED_OPERATIONS, OPERATION_RETENTION_SECONDS,
    bluetooth::After,
    params::{DeviceOperation, DeviceOperationParams},
    refusals::{Fault, NoRequest, NotBegun, Trouble},
    requests::{MOST_OPERATIONS, MOST_OPERATIONS_OF_ONE, Operation, Operations, Stage},
};
use shelllist_daemon_core::{
    OperationLimits, OwnedOperation, OwnedOperations, RecentResults,
    socket::{Answer, NotDone, Refused, Unknown},
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

use crate::{
    backend::{BluetoothBackend, OperationProgress, fault},
    places::{Place, Places},
    task::{Finishing, Stopping},
};

#[cfg(test)]
mod tests;

const TERMINAL_RETENTION: Duration = Duration::from_secs(OPERATION_RETENTION_SECONDS);
/// How long a worker may take to stop after it was told to. It stops at its next wait, and no
/// step of an operation holds its thread for long: what would do that has a thread of its own.
const WORKER_LIMIT: Duration = Duration::from_secs(10);
/// How long the end of the daemon waits for operations that are being cancelled. They are
/// told to end, and need no answer for it.
const STOP_LIMIT: Duration = Duration::from_secs(1);
const LIMITS: OperationLimits = OperationLimits {
    total: MOST_OPERATIONS,
    per_owner: MOST_OPERATIONS_OF_ONE,
};
const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

/// An operation that goes on. Its watches end when `steps` is dropped.
struct Running {
    /// `None`: it is being cancelled.
    worker: Option<JoinHandle<()>>,
    steps: watch::Sender<Operation>,
    _place: Place,
}

impl Running {
    fn step(&self, stage: Stage, after: After) {
        self.steps.send_modify(|operation| {
            operation.revision += 1;
            operation.stage = stage;
            operation.snapshot = after.map(Arc::new);
        });
    }
}

fn listed(operation: &Operation) -> Operation {
    Operation {
        snapshot: None,
        ..operation.clone()
    }
}

struct State {
    active: OwnedOperations<Running>,
    recent: RecentResults<Ended>,
}

struct Ended {
    owner: Option<String>,
    /// Nobody sends into it any more, but what was sent last is still there.
    last: watch::Receiver<Operation>,
}

impl State {
    /// Ends an operation, unless it has an end already.
    fn end(&mut self, request_id: &str, stage: Stage, after: After) {
        if let Some(ended) = self.active.claim(request_id) {
            ended.value.step(stage, after);
            let last = Ended {
                owner: ended.owner.clone(),
                last: ended.value.steps.subscribe(),
            };
            self.recent.record(request_id.to_owned(), ended.owner, last);
        }
    }
}

pub(super) struct OperationCoordinator {
    backend: Arc<dyn BluetoothBackend>,
    // Active -> retained terminal and publication are one critical section.
    state: Mutex<State>,
    places: Places,
    cancellations: Finishing,
    worker_limit: Duration,
    stopping: Stopping,
}

impl OperationCoordinator {
    pub(super) fn new(backend: Arc<dyn BluetoothBackend>, stopping: Stopping) -> Arc<Self> {
        Arc::new(Self {
            backend,
            places: Places::new(LIMITS.total, LIMITS.per_owner),
            state: Mutex::new(State {
                active: OwnedOperations::new(LIMITS),
                recent: RecentResults::new(MAX_ENDED_OPERATIONS, Some(TERMINAL_RETENTION)),
            }),
            cancellations: Finishing::default(),
            worker_limit: WORKER_LIMIT,
            stopping,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        let mut state = self.state();
        (state.active.iter().count(), state.recent.values().count())
    }

    /// Those of one caller. The state of all devices is not in them: with each of them it would
    /// be there again.
    pub(super) fn of(&self, owner: &str) -> Operations {
        let mut state = self.state();
        let State { active, recent } = &mut *state;
        let active = active
            .iter()
            .filter(|(_, it)| it.owner.as_deref() == Some(owner))
            .map(|(id, it)| (id.clone(), listed(&it.value.steps.borrow())));
        let mut active: Vec<_> = active.collect();
        active.sort_by(|a, b| a.0.cmp(&b.0));
        let recent = recent.values();
        let recent = recent.filter(|it| it.owner.as_deref() == Some(owner));
        Operations {
            active: active.into_iter().map(|(_, operation)| operation).collect(),
            recent: recent.map(|it| listed(&it.last.borrow())).collect(),
        }
    }

    /// One of them from how it is now to its end, also if it is over.
    pub(super) fn follow(
        &self,
        request_id: &str,
        owner: &str,
    ) -> Answer<watch::Receiver<Operation>, NoRequest> {
        let mut state = self.state();
        let active = state.active.get_owned(request_id, Some(owner));
        let steps = match active {
            Some(running) => Some(running.steps.subscribe()),
            None => {
                let ended = state.recent.get_owned(request_id, Some(owner));
                ended.map(|it| it.last.clone())
            }
        };
        steps.ok_or(NOT_KNOWN)
    }

    /// It is its `owner` who can follow and cancel it, and it takes one of the places of the
    /// `program`.
    pub(super) fn start(
        self: &Arc<Self>,
        params: DeviceOperationParams,
        owner: &str,
        program: &str,
    ) -> Answer<Operation, NotBegun> {
        let DeviceOperationParams {
            key: device_key,
            operation,
        } = params;
        let mut state = self.state();
        let taken = |(_, it): (_, &OwnedOperation<Running>)| {
            it.value.steps.borrow().device_key == device_key
        };
        if state.active.iter().any(taken) {
            return Err(Refused::Said(NotBegun::DeviceBusy));
        }
        let place = self.places.take(program);
        let place = place.ok_or(Refused::NotDone(NotDone::Busy))?;
        let request_id = format!("operation-{}", uuid::Uuid::new_v4());
        let queued = Operation {
            request_id: request_id.clone(),
            revision: 1,
            device_key: device_key.clone(),
            kind: operation.kind(),
            stage: Stage::Queued,
            snapshot: None,
        };
        tracing::info!(%request_id, %device_key, kind = ?queued.kind, "operation on a device queued");
        let steps = watch::Sender::new(queued.clone());
        // It waits for `state`, and so finds itself there.
        let (execution, id) = (Arc::clone(self), request_id.clone());
        let worker = crate::task::spawn("device-operation", async move {
            execution.run(id, device_key, operation).await;
        });
        let abort = worker.abort_handle();
        let running = Running {
            worker: Some(worker),
            steps,
            _place: place,
        };
        let owner = Some(owner.to_owned());
        if state.active.insert(request_id, owner, running).is_err() {
            abort.abort();
            return Err(Refused::NotDone(NotDone::Busy));
        }
        Ok(queued)
    }

    /// Answers when it has ended. What becomes of it does not hang on whoever waits here.
    pub(super) async fn cancel(
        self: &Arc<Self>,
        request_id: &str,
        owner: &str,
    ) -> Answer<Operation, NoRequest> {
        let mut steps = {
            let mut state = self.state();
            if state.active.get_owned(request_id, Some(owner)).is_none() {
                return Err(NOT_KNOWN);
            }
            let running = state.active.get_mut(request_id).ok_or(NOT_KNOWN)?;
            if let Some(worker) = running.worker.take() {
                worker.abort();
                // The operation stays where it is, and its device taken, until the worker has
                // stopped and BlueZ has ended what it was doing for it.
                let (coordinator, id) = (Arc::clone(self), request_id.to_owned());
                let device_key = running.steps.borrow().device_key.clone();
                self.cancellations.spawn(async move {
                    let stopped = timeout(coordinator.worker_limit, worker).await;
                    let stage = if stopped.is_ok() {
                        coordinator.backend.settled(&device_key).await;
                        tracing::info!(request_id = %id, "operation on a device cancelled; what it did stays");
                        Stage::Cancelled
                    } else {
                        // It may still do something. The backend begins nothing else with the
                        // device as long as it does.
                        tracing::error!(request_id = %id, "an operation on a device does not stop");
                        Stage::Failed(Fault::Said(Trouble::Late))
                    };
                    coordinator.state().end(&id, stage, None);
                });
            }
            running.steps.subscribe()
        };
        let ended = steps.wait_for(|operation| operation.stage.is_over()).await;
        match ended {
            Ok(operation) => Ok(operation.clone()),
            // The daemon stops, and has no time left for a last word.
            Err(_) => Err(Refused::Unknown(Unknown::Unconfirmed)),
        }
    }

    pub(super) async fn cancel_owner(self: &Arc<Self>, owner: &str) {
        let ids: Vec<_> = {
            let state = self.state();
            let owned = state.active.iter();
            let owned = owned.filter(|(_, it)| it.owner.as_deref() == Some(owner));
            owned.map(|(id, _)| id.clone()).collect()
        };
        // All at once: each may have to wait for BlueZ.
        futures::future::join_all(ids.iter().map(|id| self.cancel(id, owner))).await;
    }

    /// Ends the operations that still run, without a word to their callers.
    pub(super) async fn shutdown(&self) {
        let running = {
            let mut state = self.state();
            let ids: Vec<_> = state.active.iter().map(|(id, _)| id.clone()).collect();
            ids.iter()
                .filter_map(|id| state.active.get_mut(id)?.worker.take())
                .collect::<Vec<_>>()
        };
        for worker in running {
            worker.abort();
            let _ = worker.await;
        }
        self.cancellations.finish(STOP_LIMIT).await;
    }

    async fn run(self: Arc<Self>, request_id: String, device_key: String, what: DeviceOperation) {
        let progress = self.progress(&request_id);
        progress(Stage::Running);
        let work = self.backend.device_operation(&device_key, &what, progress);
        let work = crate::task::catch("Bluetooth backend device operation", work);
        // Without a word to the caller, and without the next step of the operation.
        let Some(result) = self.stopping.unless(work).await else {
            return;
        };
        let (stage, after) = match result {
            Ok(after) => {
                tracing::info!(%request_id, "operation on a device completed");
                (Stage::Completed, after)
            }
            Err(error) => {
                tracing::warn!(%request_id, error = %format!("{error:#}"), "operation on a device failed");
                (Stage::Failed(fault(error)), None)
            }
        };
        self.state().end(&request_id, stage, after);
    }

    /// Says how far it is, until it has ended or is being cancelled.
    fn progress(self: &Arc<Self>, request_id: &str) -> OperationProgress {
        let (coordinator, id) = (Arc::clone(self), request_id.to_owned());
        Arc::new(move |stage| {
            let mut state = coordinator.state();
            if let Some(running) = state.active.get_mut(&id)
                && running.worker.is_some()
            {
                running.step(stage, None);
            }
        })
    }
}
