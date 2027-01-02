//! Events and to-dos, as a calendar shows them.
use std::sync::Arc;

use bar_api::activity::{
    agenda::{NotChanged, NotRead},
    calendar::{
        ActivityRange, CompleteTodoRequest, CreateTodoRequest, Handler, RangeRequest, TodoItem,
        TodoRequest,
    },
};
use shelllist_daemon_core::socket::Answer;
use shelllist_daemon_tokio::frames::Asker;

use super::ActivityDaemon;
use crate::activity::refusal::refused;

impl Handler for ActivityDaemon {
    type Caller = Asker;

    async fn query_range(&self, asked: RangeRequest, _: Asker) -> Answer<ActivityRange, NotRead> {
        let range = self
            .activity
            .query_range(asked.from_unix_ms, asked.to_unix_ms);
        range.await.map_err(refused)
    }

    async fn create_todo(&self, new: CreateTodoRequest, _: Asker) -> Answer<TodoItem, NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move {
                activity
                    .create_todo(new.title, new.due_unix_ms, new.due_date, new.priority)
                    .await
            })
            .await
    }

    async fn complete_todo(
        &self,
        request: CompleteTodoRequest,
        _: Asker,
    ) -> Answer<TodoItem, NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move { activity.complete_todo(&request.id, request.completed).await })
            .await
    }

    async fn delete_todo(&self, request: TodoRequest, _: Asker) -> Answer<(), NotChanged> {
        let activity = Arc::clone(&self.activity);
        self.work
            .change(async move { activity.delete_todo(&request.id).await })
            .await
    }
}
