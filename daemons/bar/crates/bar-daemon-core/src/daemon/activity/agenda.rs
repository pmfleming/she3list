//! The items of the agenda.
use std::sync::Arc;

use bar_api::activity::agenda::{
    Create, Delete, Get, Handler, Item, ListRequest, ListResult, MarkersRequest, MarkersResult,
    MutationResult, NotATime, NotChanged, NotRead, Patch, Receipt, Schedule, TypedSchedule,
};
use shelllist_daemon_core::socket::Answer;
use shelllist_daemon_tokio::frames::Asker;

use super::ActivityDaemon;
use crate::activity::{agenda_schedule, refusal::refused};

impl Handler for ActivityDaemon {
    type Caller = Asker;

    async fn list(&self, request: ListRequest, _: Asker) -> Answer<ListResult, NotRead> {
        self.activity.agenda_list(request).await.map_err(refused)
    }

    async fn get_item(&self, request: Get, _: Asker) -> Answer<Item, NotRead> {
        self.activity.agenda_get(&request.id).await.map_err(refused)
    }

    async fn create_item(&self, new: Create, _: Asker) -> Answer<MutationResult, NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move { activity.agenda_create(new.request_id, new.item).await })
            .await
    }

    async fn patch_item(&self, it: Patch, _: Asker) -> Answer<MutationResult, NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move {
                activity
                    .agenda_patch(it.request_id, it.id, it.expected_revision, it.patch)
                    .await
            })
            .await
    }

    async fn delete_item(&self, it: Delete, _: Asker) -> Answer<MutationResult, NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move {
                activity
                    .agenda_delete(it.request_id, it.id, it.expected_revision)
                    .await
            })
            .await
    }

    async fn mark_days(&self, days: MarkersRequest, _: Asker) -> Answer<MarkersResult, NotRead> {
        self.activity.agenda_markers(days).await.map_err(refused)
    }

    async fn read_receipt(
        &self,
        request: Receipt,
        _: Asker,
    ) -> Answer<Option<MutationResult>, NotRead> {
        let receipt = self.activity.agenda_receipt(request.request_id);
        receipt.await.map_err(refused)
    }

    async fn read_schedule(&self, typed: TypedSchedule, _: Asker) -> Answer<Schedule, NotATime> {
        agenda_schedule::parse(typed).map_err(refused)
    }
}
