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
    use super::{ActivityApi, ActivityService, StateStore, Value};
    use serde_json::json;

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

    #[tokio::test]
    async fn isolated_live_todo_lifecycle_matches_generated_replies_and_persists_once() {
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
        let fixture = crate::protocol::activity_contract_fixture().await;
        let cases = &fixture["cases"];
        let created = api
            .dispatch("todos.create", cases["create"]["params"].clone())
            .await;
        let mut expected = cases["create"]["success"].clone();
        // IDs/timestamps are allocated by the live service, not fixture constants.
        let id = created["data"]["todo"]["id"].as_str().unwrap();
        let timestamp = &created["data"]["todo"]["created_unix_ms"];
        assert!(id.starts_with("local:"));
        assert!(timestamp.as_i64().unwrap() > 0);
        expected["data"]["todo"]["id"] = json!(id);
        expected["data"]["todo"]["created_unix_ms"] = timestamp.clone();
        assert_eq!(created, expected);
        for (key, completed) in [("complete", true), ("reopen", false)] {
            let reply = api
                .dispatch("todos.complete", json!({"id":id, "completed":completed}))
                .await;
            let mut expected = cases[key]["success"].clone();
            expected["data"]["todo"]["id"] = json!(id);
            expected["data"]["todo"]["created_unix_ms"] = timestamp.clone();
            if completed {
                assert!(
                    reply["data"]["todo"]["completed_unix_ms"].as_i64().unwrap()
                        >= timestamp.as_i64().unwrap()
                );
                expected["data"]["todo"]["completed_unix_ms"] =
                    reply["data"]["todo"]["completed_unix_ms"].clone();
            }
            assert_eq!(reply, expected);
        }
        let range = api
            .dispatch("activity.queryRange", cases["range"]["params"].clone())
            .await;
        assert_eq!(range["data"]["activity_range"]["todos"], json!([]));
        let catalog = api.dispatch("agenda.list", json!({})).await;
        assert_eq!(catalog["data"]["items"][0]["id"], id);
        assert_eq!(state.snapshot().await.activity.incomplete_todo_count, 1);
        assert!(
            !path.exists(),
            "legacy JSON must not be created or dual-written"
        );
        let persisted = api.activity.data_snapshot_for_test().await;
        assert_eq!(persisted.items.len(), 1);
        assert_eq!(
            api.dispatch("todos.delete", json!({"id":id})).await,
            crate::api::success(json!({"deleted":id}))
        );
        assert_eq!(state.snapshot().await.activity.incomplete_todo_count, 0);
        for (key, method) in [
            ("create", "todos.create"),
            ("complete", "todos.complete"),
            ("delete", "todos.delete"),
            ("range", "activity.queryRange"),
        ] {
            let case = &cases[key];
            for (params, expected) in [
                (case["failed_params"].clone(), &case["failed"]),
                (Value::Null, &case["rejected"]),
            ] {
                assert_eq!(api.dispatch(method, params).await, *expected);
            }
        }
        assert_eq!(
            api.dispatch("todos.unknown", json!({})).await,
            crate::api::unsupported_method("todos.unknown")
        );
        assert_eq!(
            api.dispatch("activity.refresh", json!({})).await["ok"],
            true
        );
        assert!(!path.exists());
        assert!(api.activity.data_snapshot_for_test().await.items.is_empty());
    }
}
