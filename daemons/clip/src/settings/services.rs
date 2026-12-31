//! Direct policy access to the embedded store; no external service control.
use async_trait::async_trait;

use crate::history_store::{HistoryStore, StorePolicy};

#[async_trait]
pub(super) trait PolicyControl: Send + Sync {
    async fn policy(&self) -> Result<StorePolicy, String>;
    /// How many entries the new limits have removed.
    async fn apply(&self, policy: StorePolicy) -> Result<u64, String>;
    /// How many entries there are that are no favourites, and how many that are.
    async fn held(&self) -> Result<(u64, u64), String> {
        Ok((0, 0))
    }
    /// Why nothing can be recorded, whatever the settings are.
    async fn usable(&self) -> Result<(), String> {
        self.policy().await.map(drop)
    }
    async fn close(&self) -> Result<(), String> {
        let mut policy = self.policy().await?;
        policy.admission = false;
        self.apply(policy).await.map(drop)
    }
}

#[async_trait]
impl PolicyControl for HistoryStore {
    async fn policy(&self) -> Result<StorePolicy, String> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.policy().map_err(|error| error.to_string()))
            .await
            .map_err(|_| "Store policy task failed".to_owned())?
    }

    async fn held(&self) -> Result<(u64, u64), String> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.held().map_err(|error| error.to_string()))
            .await
            .map_err(|_| "Store policy task failed".to_owned())?
    }

    async fn apply(&self, policy: StorePolicy) -> Result<u64, String> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            store
                .apply_policy(policy)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "Store policy task failed".to_owned())?
    }
}

/// There is no store: for this reason, or as none was ever attached to an API-only instance.
#[derive(Default)]
pub(super) struct Unavailable(pub Option<String>);

impl Unavailable {
    fn reason(&self) -> String {
        let reason = self.0.as_deref();
        reason.unwrap_or("History store is unavailable").into()
    }
}

#[async_trait]
impl PolicyControl for Unavailable {
    async fn policy(&self) -> Result<StorePolicy, String> {
        Err(self.reason())
    }
    async fn apply(&self, _: StorePolicy) -> Result<u64, String> {
        Err(self.reason())
    }
    async fn usable(&self) -> Result<(), String> {
        self.0.clone().map_or(Ok(()), Err)
    }
    async fn close(&self) -> Result<(), String> {
        // API-only fixtures have no attached store to admit writes.
        Ok(())
    }
}
