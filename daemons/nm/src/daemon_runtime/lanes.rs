//! NetworkManager error mapping and sizing around the shared blocking lane.
use crate::error::{DomainError, ErrorOperation};
use anyhow::Result;
use shelllist_daemon_core::socket::{NotDone, Refused};
use shelllist_daemon_tokio::LaneError;

pub(super) struct BlockingLane {
    lane: shelllist_daemon_tokio::BlockingLane,
    name: &'static str,
}

impl BlockingLane {
    pub(super) fn start(
        runtime: &tokio::runtime::Handle,
        name: &'static str,
        capacity: usize,
        concurrency: usize,
    ) -> Self {
        Self {
            lane: shelllist_daemon_tokio::BlockingLane::start(runtime, name, capacity, concurrency),
            name,
        }
    }

    fn error(&self, operation: ErrorOperation, error: LaneError) -> anyhow::Error {
        let (message, refused) = match error {
            LaneError::Full => (
                "daemon work queue is full",
                Some(Refused::NotDone(NotDone::Busy)),
            ),
            LaneError::Closed => (
                "daemon runtime has stopped",
                Some(Refused::NotDone(NotDone::Stopping)),
            ),
            LaneError::Panicked => ("daemon blocking job panicked", None),
        };
        let error = DomainError::internal(operation, message).with_detail("queue", self.name);
        match refused {
            Some(refused) => error.refusing(refused),
            None => error,
        }
        .into()
    }

    pub(super) fn try_submit(
        &self,
        operation: ErrorOperation,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<()> {
        self.lane
            .try_submit(job)
            .map_err(|error| self.error(operation, error))
    }

    pub(super) fn call<T: Send + 'static>(
        &self,
        operation: ErrorOperation,
        task: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.lane
            .call(task)
            .map_err(|error| self.error(operation, error))?
    }

    pub(super) async fn shutdown(&self) {
        self.lane.shutdown(super::RUNTIME_SHUTDOWN_TIMEOUT).await;
    }
}
