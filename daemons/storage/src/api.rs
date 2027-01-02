// What the daemon does for each method: from the message to the storage and back. All of
// it reads or writes files, so none of it runs on a thread that serves the socket.
use crate::service::Storage;
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::Asker;
use std::{panic::resume_unwind, sync::Arc};
use storage_api::{
    model::{Inventory, Policy, Run, State},
    params::CleanParams,
    refusals::{Busy, NotCleaned},
    storage::Handler,
};

// The daemon as its callers meet it.
pub(crate) struct StorageDaemon {
    pub(crate) storage: Arc<Storage>,
}
shelllist_daemon_tokio::serve_tables! {
    service: StorageDaemon;
    daemon: storage_api::StorageDaemon;
    tables: [storage_api::storage];
}
impl StorageDaemon {
    async fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Arc<Storage>) -> T + Send + 'static,
    ) -> T {
        let storage = Arc::clone(&self.storage);
        let done = tokio::task::spawn_blocking(move || work(&storage)).await;
        // Nobody aborts it, so it can only have panicked, and the listener says that.
        done.unwrap_or_else(|error| resume_unwind(error.into_panic()))
    }
}
impl Handler for StorageDaemon {
    type Caller = Asker;

    async fn state(&self, (): (), _: Asker) -> Answer<State, Never> {
        Ok(self.with(|storage| storage.state()).await)
    }
    async fn inventory(&self, (): (), _: Asker) -> Answer<Option<Inventory>, Never> {
        Ok(self.with(|storage| storage.inventory()).await)
    }
    async fn history(&self, (): (), _: Asker) -> Answer<Vec<Run>, Never> {
        Ok(self.with(|storage| storage.history()).await)
    }
    async fn scan(&self, (): (), _: Asker) -> Answer<(), Busy> {
        self.with(Storage::scan).await
    }
    async fn clean(&self, asked: CleanParams, _: Asker) -> Answer<(), NotCleaned> {
        self.with(|storage| storage.clean(asked)).await
    }
    async fn cancel(&self, (): (), _: Asker) -> Answer<bool, Never> {
        Ok(self.with(|storage| storage.cancel()).await)
    }
    async fn set_policy(&self, policy: Policy, _: Asker) -> Answer<Policy, Busy> {
        self.with(|storage| storage.set_policy(policy)).await
    }
}
