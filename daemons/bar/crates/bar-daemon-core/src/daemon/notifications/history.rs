//! The notifications of the past, and their deletion.
use bar_api::notifications::history::{
    DeleteConfirmation, DeleteRequest, DeleteScope, Handler, HistoryNotification, HistoryPage,
    HistoryQuery, HistoryRequest, NotDeleted, NotRead,
};
use shelllist_daemon_core::socket::Answer;
use shelllist_daemon_tokio::frames::Asker;

use super::NotificationDaemon;
use crate::activity::refusal::refused;

impl Handler for NotificationDaemon {
    type Caller = Asker;

    async fn list(
        &self,
        page: HistoryRequest,
        _: Asker,
    ) -> Answer<Vec<HistoryNotification>, NotRead> {
        let list = self.engine()?.history(page.before_history_id, page.limit);
        list.await.map_err(refused)
    }

    async fn query_history(&self, query: HistoryQuery, _: Asker) -> Answer<HistoryPage, NotRead> {
        self.engine()?.query_history(query).await.map_err(refused)
    }

    async fn prepare_delete(
        &self,
        scope: DeleteScope,
        asker: Asker,
    ) -> Answer<DeleteConfirmation, NotDeleted> {
        self.change(|engine| async move {
            let caller = asker.caller();
            let prepare = engine.prepare_delete(caller.id(), scope.app_key, scope.selected);
            let prepared = prepare.await;
            // It may have gone before the ticket was there, and nobody says that twice.
            if caller.is_gone() {
                engine.forget_deletes(caller.id());
            }
            prepared
        })
        .await
    }

    async fn delete(&self, request: DeleteRequest, asker: Asker) -> Answer<u32, NotDeleted> {
        self.change(|engine| async move {
            let owner = asker.caller().id();
            if request.cancel {
                return engine.cancel_delete(owner, &request.token).map(|()| 0);
            }
            engine.delete_confirmed(owner, &request.token).await
        })
        .await
    }
}
