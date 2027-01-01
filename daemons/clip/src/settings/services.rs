//! Direct policy access to the embedded store; no external service control.
use std::sync::Mutex;

use async_trait::async_trait;

use crate::{
    backend::{BackendError, BackendResult, operation_error},
    history_store::{HistoryStore, StorePolicy},
};

#[async_trait]
pub(super) trait PolicyControl: Send + Sync {
    async fn policy(&self) -> BackendResult<StorePolicy>;
    /// How many entries the new limits have removed.
    async fn apply(&self, policy: StorePolicy) -> BackendResult<u64>;
    /// How many entries there are that are no favourites, and how many that are.
    async fn held(&self) -> BackendResult<(u64, u64)>;
    /// Why nothing can be recorded, whatever the settings are.
    async fn usable(&self) -> BackendResult<()> {
        self.policy().await.map(drop)
    }
    async fn close(&self) -> BackendResult<()> {
        let mut policy = self.policy().await?;
        policy.admission = false;
        self.apply(policy).await.map(drop)
    }
}

#[async_trait]
impl PolicyControl for HistoryStore {
    async fn policy(&self) -> BackendResult<StorePolicy> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.policy())
            .await
            .map_err(operation_error)?
    }

    async fn held(&self) -> BackendResult<(u64, u64)> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.held())
            .await
            .map_err(operation_error)?
    }

    async fn apply(&self, policy: StorePolicy) -> BackendResult<u64> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.apply_policy(policy))
            .await
            .map_err(operation_error)?
    }
}

/// For an instance to which no store was ever attached.
#[derive(Default)]
pub(super) struct InMemory(Mutex<StorePolicy>);

#[async_trait]
impl PolicyControl for InMemory {
    async fn policy(&self) -> BackendResult<StorePolicy> {
        self.0.lock().map(|it| it.clone()).map_err(operation_error)
    }
    async fn held(&self) -> BackendResult<(u64, u64)> {
        Ok((0, 0))
    }
    async fn apply(&self, policy: StorePolicy) -> BackendResult<u64> {
        *self.0.lock().map_err(operation_error)? = policy;
        Ok(0)
    }
}

/// There is no store, for this reason.
pub(super) struct Unavailable(pub BackendError);

#[async_trait]
impl PolicyControl for Unavailable {
    async fn policy(&self) -> BackendResult<StorePolicy> {
        Err(self.0.clone())
    }
    async fn held(&self) -> BackendResult<(u64, u64)> {
        Err(self.0.clone())
    }
    async fn apply(&self, _: StorePolicy) -> BackendResult<u64> {
        Err(self.0.clone())
    }
    async fn close(&self) -> BackendResult<()> {
        // Nothing can be written where there is nothing.
        Ok(())
    }
}
