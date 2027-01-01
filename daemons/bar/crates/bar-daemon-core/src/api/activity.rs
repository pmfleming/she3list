use bar_api::{
    CallError, NoParams,
    activity::{
        self, Refreshed,
        agenda::{
            Create, Delete, Get, Item, ListRequest, ListResult, MarkersRequest, MarkersResult,
            MutationResult, Patch, Receipt, Request as TypedSchedule, Schedule,
        },
        calendar::{
            ActivityRange, CompleteTodoRequest, CreateTodoRequest, RangeRequest, TodoItem,
            TodoRequest,
        },
        location::{Add, LocationControl, Place, Remove, Request as Control, Saved, Search},
    },
    replies::ErrorCode,
};

use crate::{
    activity::ActivityService,
    protocol::{
        self, Refusal,
        activity_wire::{self, failed},
    },
    state::StateStore,
    timezone,
};
use serde_json::Value;
use std::sync::Arc;

// Once admitted, a mutation owns commit + cache publication independently of
// the transport waiter. Dropping a socket/D-Bus request must not cancel that
// publication after the database has committed.
async fn finish_mutation<T: Send + 'static>(
    operation: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::spawn(operation).await.map_err(|error| {
        anyhow::anyhow!("agenda mutation owner failed; resolve outcome by receipt: {error}")
    })?
}

pub(super) struct ActivityApi {
    state: StateStore,
    activity: Arc<ActivityService>,
}
impl ActivityApi {
    pub(super) fn new(state: StateStore, activity: Arc<ActivityService>) -> Self {
        Self { state, activity }
    }
    pub(super) async fn dispatch(&self, method: &str, params: Value) -> Value {
        let request = activity::Request::decode(method, params);
        // These go to a service on the system bus. Without the bus that is the answer,
        // whatever the parameters are.
        if method.starts_with("location.")
            && matches!(request, Err(CallError::Params(_)))
            && let Err(error) = zbus::Connection::system().await
        {
            return protocol::answer(Err::<(), _>(location_failed(error)));
        }
        match request {
            Ok(request) => protocol::answer(request.dispatch(self, None).await),
            Err(error) => protocol::refuse(method, error),
        }
    }

    async fn saved(&self, id: String) -> Saved {
        let activity = self.state.read(|s| s.activity.clone()).await;
        Saved { id, activity }
    }
}

fn location_failed(error: impl std::fmt::Display) -> Refusal {
    Refusal::new(ErrorCode::LocationError, error.to_string())
}

impl activity::Handler for ActivityApi {
    type Error = Refusal;

    async fn refresh(&self, _: NoParams, _: Option<String>) -> Result<Refreshed, Refusal> {
        self.activity.request_refresh().await;
        let activity = self.state.read(|s| s.activity.clone()).await;
        Ok(activity_wire::refreshed(activity))
    }

    async fn search_locations(
        &self,
        request: Search,
        _: Option<String>,
    ) -> Result<Vec<Place>, Refusal> {
        let places = crate::activity::place_search::search(&request.query).await;
        places.map_err(location_failed)
    }

    async fn add_location(&self, request: Add, _: Option<String>) -> Result<Saved, Refusal> {
        let added = self.activity.add_city(request.place, request.revision);
        Ok(self.saved(added.await.map_err(location_failed)?).await)
    }

    async fn remove_location(&self, request: Remove, _: Option<String>) -> Result<Saved, Refusal> {
        let removed = self.activity.remove_city(&request.id, request.revision);
        removed.await.map_err(location_failed)?;
        Ok(self.saved(request.id).await)
    }

    async fn location_status(
        &self,
        _: NoParams,
        _: Option<String>,
    ) -> Result<LocationControl, Refusal> {
        timezone::control_status().await.map_err(location_failed)
    }

    async fn query_range(
        &self,
        request: RangeRequest,
        _: Option<String>,
    ) -> Result<ActivityRange, Refusal> {
        let range = (self.activity).query_range(request.from_unix_ms, request.to_unix_ms);
        range.await.map_err(failed(ErrorCode::ActivityQueryFailed))
    }

    async fn create_todo(
        &self,
        request: CreateTodoRequest,
        _: Option<String>,
    ) -> Result<TodoItem, Refusal> {
        let activity = Arc::clone(&self.activity);
        let create = async move {
            let due = (request.due_unix_ms, request.due_date);
            activity
                .create_todo(request.title, due.0, due.1, request.priority)
                .await
        };
        let created = finish_mutation(create).await;
        created.map_err(failed(ErrorCode::TodoCreateFailed))
    }

    async fn complete_todo(
        &self,
        request: CompleteTodoRequest,
        _: Option<String>,
    ) -> Result<TodoItem, Refusal> {
        let activity = Arc::clone(&self.activity);
        let complete = async move { activity.complete_todo(&request.id, request.completed).await };
        let completed = finish_mutation(complete).await;
        completed.map_err(failed(ErrorCode::TodoCompleteFailed))
    }

    async fn delete_todo(
        &self,
        request: TodoRequest,
        _: Option<String>,
    ) -> Result<String, Refusal> {
        let activity = Arc::clone(&self.activity);
        let delete = async move {
            activity.delete_todo(&request.id).await?;
            Ok(request.id)
        };
        let deleted = finish_mutation(delete).await;
        deleted.map_err(failed(ErrorCode::TodoDeleteFailed))
    }

    async fn list_agenda(
        &self,
        request: ListRequest,
        _: Option<String>,
    ) -> Result<ListResult, Refusal> {
        let list = self.activity.agenda_list(request).await;
        list.map_err(failed(ErrorCode::AgendaError))
    }

    async fn get_item(&self, request: Get, _: Option<String>) -> Result<Item, Refusal> {
        let item = self.activity.agenda_get(&request.id).await;
        item.map_err(failed(ErrorCode::AgendaError))
    }

    async fn create_item(
        &self,
        request: Create,
        _: Option<String>,
    ) -> Result<MutationResult, Refusal> {
        let activity = Arc::clone(&self.activity);
        let create = async move {
            activity
                .agenda_create(request.request_id, request.item)
                .await
        };
        let created = finish_mutation(create).await;
        created.map_err(failed(ErrorCode::AgendaError))
    }

    async fn patch_item(
        &self,
        request: Patch,
        _: Option<String>,
    ) -> Result<MutationResult, Refusal> {
        let activity = Arc::clone(&self.activity);
        let patch = async move {
            let expected = request.expected_revision;
            activity
                .agenda_patch(request.request_id, request.id, expected, request.patch)
                .await
        };
        let patched = finish_mutation(patch).await;
        patched.map_err(failed(ErrorCode::AgendaError))
    }

    async fn delete_item(
        &self,
        request: Delete,
        _: Option<String>,
    ) -> Result<MutationResult, Refusal> {
        let activity = Arc::clone(&self.activity);
        let delete = async move {
            activity
                .agenda_delete(request.request_id, request.id, request.expected_revision)
                .await
        };
        let deleted = finish_mutation(delete).await;
        deleted.map_err(failed(ErrorCode::AgendaError))
    }

    async fn mark_days(
        &self,
        request: MarkersRequest,
        _: Option<String>,
    ) -> Result<MarkersResult, Refusal> {
        let markers = self.activity.agenda_markers(request).await;
        markers.map_err(failed(ErrorCode::AgendaError))
    }

    async fn read_receipt(
        &self,
        request: Receipt,
        _: Option<String>,
    ) -> Result<Option<MutationResult>, Refusal> {
        let receipt = self.activity.agenda_receipt(request.request_id).await;
        receipt.map_err(failed(ErrorCode::AgendaError))
    }

    async fn read_schedule(
        &self,
        request: TypedSchedule,
        _: Option<String>,
    ) -> Result<Schedule, Refusal> {
        crate::activity::agenda_schedule::parse(request).map_err(failed(ErrorCode::AgendaError))
    }

    async fn set_manual_location(
        &self,
        request: Control,
        _: Option<String>,
    ) -> Result<LocationControl, Refusal> {
        let method = activity::Method::SetManualLocation;
        let control = timezone::control_location(&self.state, method, request);
        control.await.map_err(location_failed)
    }

    async fn return_to_automatic_location(
        &self,
        request: Control,
        _: Option<String>,
    ) -> Result<LocationControl, Refusal> {
        let method = activity::Method::ReturnToAutomaticLocation;
        let control = timezone::control_location(&self.state, method, request);
        control.await.map_err(location_failed)
    }

    async fn detect_location(
        &self,
        request: Control,
        _: Option<String>,
    ) -> Result<LocationControl, Refusal> {
        let method = activity::Method::DetectLocation;
        let control = timezone::control_location(&self.state, method, request);
        control.await.map_err(location_failed)
    }

    async fn resume_location(
        &self,
        request: Control,
        _: Option<String>,
    ) -> Result<LocationControl, Refusal> {
        let method = activity::Method::ResumeLocation;
        let control = timezone::control_location(&self.state, method, request);
        control.await.map_err(location_failed)
    }
}

#[cfg(test)]
#[path = "agenda_tests.rs"]
mod agenda_tests;

#[cfg(test)]
mod tests {
    use super::{ActivityApi, ActivityService, StateStore};
    use crate::examples::answered;
    use bar_api::{
        Call, NoParams,
        activity::{
            self, RefreshState,
            agenda::ListRequest,
            calendar::{
                CompleteTodoRequest, CreateTodoRequest, RangeRequest, TodoItem, TodoRequest,
            },
        },
        replies::ErrorCode,
    };
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::json;

    async fn call<C: Call>(api: &ActivityApi, params: &C::Params) -> Result<C::Result, ErrorCode>
    where
        C::Params: Serialize,
        C::Result: DeserializeOwned,
    {
        answered::<C>(&api.dispatch(C::NAME, json!(params)).await)
    }

    #[tokio::test]
    async fn location_api_requires_revision_and_never_removes_protected_roles() {
        let directory = tempfile::tempdir().unwrap();
        let state = StateStore::default();
        let service = ActivityService::in_dir(state.clone(), directory.path()).await;
        let api = ActivityApi::new(state, service);
        let place = json!({
            "name": "Haarlem", "country": "Netherlands", "region": "North Holland",
            "timezone": "Europe/Amsterdam", "latitude": 52.38, "longitude": 4.64,
        });
        let reply = api
            .dispatch("locations.add", json!({"place":place,"revision":1}))
            .await;
        assert_eq!(reply["ok"], true);
        let id = reply["data"]["id"].as_str().unwrap();
        assert_eq!(reply["data"]["activity"]["location_catalog"]["revision"], 2);
        for protected in ["weather:home", "current-location"] {
            assert_eq!(
                api.dispatch("locations.remove", json!({"id":protected,"revision":2}))
                    .await["ok"],
                false
            );
        }
        assert_eq!(
            api.dispatch("locations.remove", json!({"id":id,"revision":1}))
                .await["ok"],
            false
        );
        assert_eq!(
            api.dispatch("locations.remove", json!({"id":id,"revision":2}))
                .await["ok"],
            true
        );
        assert_eq!(
            api.dispatch("locations.add", json!({"place":null,"revision":3}))
                .await["ok"],
            false
        );
    }

    /// A todo of the older methods is an item of the agenda, and is kept once.
    #[tokio::test]
    async fn a_todo_from_its_creation_to_its_deletion() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("todos.json");
        let state = StateStore::default();
        let service = ActivityService::with_paths(
            state.clone(),
            directory.path().join("config.json"),
            path.clone(),
        )
        .await;
        let api = ActivityApi::new(state.clone(), service);
        let open = async || state.snapshot().await.activity.incomplete_todo_count;

        let create = CreateTodoRequest {
            title: "  Plan review  ".into(),
            due_unix_ms: None,
            due_date: Some("2026-01-15".into()),
            priority: 0,
        };
        let todo = call::<activity::CreateTodo>(&api, &create).await.unwrap();
        let expected = TodoItem {
            id: todo.id.clone(),
            source_id: "local".into(),
            title: "Plan review".into(),
            due_date: create.due_date,
            created_unix_ms: todo.created_unix_ms,
            ..TodoItem::default()
        };
        assert_eq!(todo, expected);
        assert!(todo.id.starts_with("local:") && todo.created_unix_ms > 0);
        for completed in [true, false] {
            let id = todo.id.clone();
            let request = CompleteTodoRequest { id, completed };
            let now = call::<activity::CompleteTodo>(&api, &request).await;
            let now = now.unwrap();
            let at = now.completed_unix_ms;
            assert_eq!(at.is_some(), completed);
            assert!(at.is_none_or(|at| at >= todo.created_unix_ms));
            let expected = TodoItem {
                completed,
                completed_unix_ms: at,
                ..todo.clone()
            };
            assert_eq!(now, expected);
            assert_eq!(open().await, u32::from(!completed));
        }

        // A day of another week.
        let range = RangeRequest {
            from_unix_ms: 1_768_608_000_000,
            to_unix_ms: 1_768_867_200_000,
        };
        let range = call::<activity::QueryRange>(&api, &range).await.unwrap();
        assert_eq!(range.todos, []);
        let all = ListRequest {
            query: String::new(),
            day: None,
            cursor: None,
            limit: None,
        };
        let all = call::<activity::ListAgenda>(&api, &all).await.unwrap();
        assert_eq!(all.items[0].id, todo.id);
        assert!(
            !path.exists(),
            "the file of an older version is not written"
        );
        let kept = api.activity.data_snapshot_for_test().await;
        assert_eq!(kept.items.len(), 1);

        let id = todo.id.clone();
        let deleted = call::<activity::DeleteTodo>(&api, &TodoRequest { id }).await;
        assert_eq!(deleted, Ok(todo.id));
        assert_eq!(open().await, 0);
        let refreshed = call::<activity::Refresh>(&api, &NoParams).await.unwrap();
        assert_eq!(refreshed.operation.state, RefreshState::Accepted);
    }
}
