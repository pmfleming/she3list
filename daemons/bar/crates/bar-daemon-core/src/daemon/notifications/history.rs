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
        _: Asker,
    ) -> Answer<DeleteConfirmation, NotDeleted> {
        let prepare = self.engine()?.prepare_delete(scope.app_key, scope.selected);
        prepare.await.map_err(refused)
    }

    async fn delete(&self, request: DeleteRequest, _: Asker) -> Answer<u32, NotDeleted> {
        self.change(|engine| async move {
            if request.cancel {
                engine.cancel_delete(&request.token).await;
                return Ok(0);
            }
            engine.delete_confirmed(&request.token).await
        })
        .await
    }
}
