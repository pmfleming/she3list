//! Direct policy access to the embedded store; no external service control.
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
    async fn held(&self) -> BackendResult<(u64, u64)> {
        Ok((0, 0))
    }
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

/// There is no store: for this reason, or as none was ever attached to an API-only instance.
#[derive(Default)]
pub(super) struct Unavailable(pub Option<BackendError>);

impl Unavailable {
    fn reason(&self) -> BackendError {
        let none = || BackendError::unavailable("History store is unavailable");
        self.0.clone().unwrap_or_else(none)
    }
}

#[async_trait]
impl PolicyControl for Unavailable {
    async fn policy(&self) -> BackendResult<StorePolicy> {
        Err(self.reason())
    }
    async fn apply(&self, _: StorePolicy) -> BackendResult<u64> {
        Err(self.reason())
    }
    async fn usable(&self) -> BackendResult<()> {
        self.0.clone().map_or(Ok(()), Err)
    }
    async fn close(&self) -> BackendResult<()> {
        // API-only fixtures have no attached store to admit writes.
        Ok(())
    }
}
