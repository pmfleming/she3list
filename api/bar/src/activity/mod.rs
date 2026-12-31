//! `activity-daemon`: the agenda, places and their weather, and the time zone.
use serde::{Deserialize, Serialize};
use serde_json::json;

pub mod agenda;
pub mod calendar;
pub mod location;
pub mod sky;
pub mod weather;

use crate::{NoParams, stream};
use agenda::{
    Create, Delete, Get, Item, ItemKind, ItemPatch, ListRequest, ListResult, MarkersRequest,
    MarkersResult, MutationResult, NewItem, Patch, Receipt, Request as TypedSchedule, Schedule,
    ScheduleMode,
};
use calendar::{
    ActivityEvent, ActivityRange, CompleteTodoRequest, CreateTodoRequest, RangeRequest, TodoItem,
    TodoRequest,
};
use location::{
    Add, Location, LocationControl, Place, Remove, Request as Control, Saved, Search,
    WorldClockState,
};
use sky::{LunarPhase, SubsolarPoint};
use weather::WeatherState;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityState {
    pub available: bool,
    pub syncing: bool,
    pub event_count: u32,
    pub incomplete_todo_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agenda: Option<agenda::CatalogInfo>,
    pub next_event: Option<ActivityEvent>,
    pub sources: Vec<ActivitySourceState>,
    pub world_clocks: Vec<WorldClockState>,
    #[serde(default)]
    pub locations: Vec<Location>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_catalog: Option<location::CatalogInfo>,
    pub lunar: Option<LunarPhase>,
    #[serde(default)]
    pub subsolar: Option<SubsolarPoint>,
    pub weather: WeatherState,
    pub weather_locations: Vec<WeatherState>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivitySourceState {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub available: bool,
    pub item_count: u32,
    pub error: Option<String>,
}

/// The sources are asked. [`ActivityState::syncing`] says when they are done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refreshed {
    pub activity: ActivityState,
    pub operation: RefreshOperation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshOperation {
    pub state: RefreshState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RefreshState {
    Accepted,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Refreshed(Refreshed),
    Places { places: Vec<Place> },
    Saved(Saved),
    Control { location_control: LocationControl },
    Range { activity_range: ActivityRange },
    Todo { todo: TodoItem },
    Deleted { deleted: String },
    Items(ListResult),
    Item(Item),
    Changed(MutationResult),
    Markers(MarkersResult),
    Receipt { receipt: Option<MutationResult> },
    Schedule { schedule: Schedule },
}

fn control(location_control: LocationControl) -> Reply {
    Reply::Control { location_control }
}

fn control_example(place: Option<Place>) -> Control {
    Control {
        request_id: "1".into(),
        revision: 1,
        place,
    }
}

fn place_example() -> Place {
    Place {
        name: "Lisbon".into(),
        country: "Portugal".into(),
        region: String::new(),
        timezone: "Europe/Lisbon".into(),
        latitude: 38.72,
        longitude: -9.14,
    }
}

fn item_example() -> NewItem {
    NewItem {
        kind: ItemKind::Event,
        title: "Plan release".into(),
        notes: String::new(),
        links: Vec::new(),
        schedule: Schedule::default(),
        event: None,
        task: None,
    }
}

fn todo(todo: TodoItem) -> Reply {
    Reply::Todo { todo }
}

shelllist_daemon_core::declare_api! {
    daemons: [crate::ActivityDaemon];
    reply: Reply;
    Refresh {
        name: "activity.refresh", params: NoParams, result: Refreshed, handler: refresh,
        reply: Reply::Refreshed, response_key: "", stream: stream::ACTIVITY, example: NoParams,
        registry: json!({"params": {}, "result": "activity"}),
    }
    SearchLocations {
        name: "locations.search", params: Search, result: Vec<Place>, handler: search_locations,
        reply: |places| Reply::Places { places }, response_key: "places",
        example: Search { query: "Lisbon".into() },
        registry: json!({"params": {"query": "string"}, "result": "places"}),
    }
    AddLocation {
        name: "locations.add", params: Add, result: Saved, handler: add_location,
        reply: Reply::Saved, response_key: "", stream: stream::ACTIVITY,
        example: Add { place: place_example(), revision: 1 },
        registry: json!({"params": {"place": "object", "revision": "integer"}, "result": "activity"}),
    }
    RemoveLocation {
        name: "locations.remove", params: Remove, result: Saved, handler: remove_location,
        reply: Reply::Saved, response_key: "", stream: stream::ACTIVITY,
        example: Remove { id: "city:1".into(), revision: 1 },
        registry: json!({"params": {"id": "string", "revision": "integer"}, "result": "activity"}),
    }
    LocationStatus {
        name: "location.status", params: NoParams, result: LocationControl, handler: location_status,
        reply: control, response_key: "location_control", stream: stream::TIMEZONE,
        example: NoParams,
        registry: json!({"params": {}, "result": "location_control"}),
    }
    SetManualLocation {
        name: "location.setManual", params: Control, result: LocationControl, handler: set_manual_location,
        reply: control, response_key: "location_control", stream: stream::TIMEZONE,
        example: control_example(Some(place_example())),
        registry: json!({
            "params": {"place": "object", "revision": "integer", "request_id": "string"},
            "result": "location_control",
        }),
    }
    ReturnToAutomaticLocation {
        name: "location.returnToAutomatic", params: Control, result: LocationControl, handler: return_to_automatic_location,
        reply: control, response_key: "location_control", stream: stream::TIMEZONE,
        example: control_example(None),
        registry: json!({
            "params": {"place": "null", "revision": "integer", "request_id": "string"},
            "result": "location_control",
        }),
    }
    DetectLocation {
        name: "location.detect", params: Control, result: LocationControl, handler: detect_location,
        reply: control, response_key: "location_control", stream: stream::TIMEZONE,
        example: control_example(None),
        registry: json!({
            "params": {"revision": "integer", "request_id": "string"},
            "result": "location_control",
        }),
    }
    ResumeLocation {
        name: "location.resume", params: Control, result: LocationControl, handler: resume_location,
        reply: control, response_key: "location_control", stream: stream::TIMEZONE,
        example: control_example(None),
        registry: json!({
            "params": {"revision": "integer", "request_id": "string"},
            "result": "location_control",
        }),
    }
    QueryRange {
        name: "activity.queryRange", params: RangeRequest, result: ActivityRange, handler: query_range,
        reply: |activity_range| Reply::Range { activity_range }, response_key: "activity_range", stream: stream::ACTIVITY,
        example: RangeRequest { from_unix_ms: 1767225600000, to_unix_ms: 1769904000000 },
        registry: json!({"params": {"from_unix_ms": 1767225600000_i64, "to_unix_ms": 1769904000000_i64}, "result": "activity_range"}),
    }
    CreateTodo {
        name: "todos.create", params: CreateTodoRequest, result: TodoItem, handler: create_todo,
        reply: todo, response_key: "todo", stream: stream::ACTIVITY,
        example: CreateTodoRequest { title: "Plan release".into(), due_unix_ms: None, due_date: Some("2026-01-20".into()), priority: 3 },
        registry: json!({"params": {"title": "Plan release", "due_unix_ms": null, "due_date": "2026-01-20", "priority": 3}, "result": "todo"}),
    }
    CompleteTodo {
        name: "todos.complete", params: CompleteTodoRequest, result: TodoItem, handler: complete_todo,
        reply: todo, response_key: "todo", stream: stream::ACTIVITY,
        example: CompleteTodoRequest { id: "local-1".into(), completed: true },
        registry: json!({"params": {"id": "local-1", "completed": true}, "result": "todo"}),
    }
    DeleteTodo {
        name: "todos.delete", params: TodoRequest, result: String, handler: delete_todo,
        reply: |deleted| Reply::Deleted { deleted }, response_key: "deleted", stream: stream::ACTIVITY,
        example: TodoRequest { id: "local-1".into() },
        registry: json!({"params": {"id": "local-1"}, "result": "deleted"}),
    }
    ListAgenda {
        name: "agenda.list", params: ListRequest, result: ListResult, handler: list_agenda,
        reply: Reply::Items, response_key: "", stream: stream::ACTIVITY,
        example: ListRequest { limit: Some(100), ..Default::default() },
        registry: json!({"params": {"query": "", "day": null, "cursor": null, "limit": 100}, "result": "items,next_cursor,catalog_revision,today,timezone"}),
    }
    GetItem {
        name: "agenda.get", params: Get, result: Item, handler: get_item,
        reply: Reply::Item, response_key: "", stream: stream::ACTIVITY,
        example: Get { id: "local-1".into() },
        registry: json!({"params": {"id": "local-1"}, "result": "item,catalog_revision"}),
    }
    CreateItem {
        name: "agenda.create", params: Create, result: MutationResult, handler: create_item,
        reply: Reply::Changed, response_key: "", stream: stream::ACTIVITY,
        example: Create { request_id: "create-1".into(), item: item_example() },
        registry: json!({"params": {"request_id": "create-1", "item": {"kind": "event", "title": "Plan release"}}, "result": "item,catalog_revision,request_id"}),
    }
    PatchItem {
        name: "agenda.patch", params: Patch, result: MutationResult, handler: patch_item,
        reply: Reply::Changed, response_key: "", stream: stream::ACTIVITY,
        example: Patch {
            request_id: "patch-1".into(),
            id: "local-1".into(),
            expected_revision: 1,
            patch: ItemPatch { title: Some("Release".into()), ..Default::default() },
        },
        registry: json!({"params": {
                "request_id": "patch-1", "id": "local-1", "expected_revision": 1,
                "patch": {"title": "Release"},
            }, "result": "item,catalog_revision,request_id"}),
    }
    DeleteItem {
        name: "agenda.delete", params: Delete, result: MutationResult, handler: delete_item,
        reply: Reply::Changed, response_key: "", stream: stream::ACTIVITY,
        example: Delete { request_id: "delete-1".into(), id: "local-1".into(), expected_revision: 1 },
        registry: json!({"params": {"request_id": "delete-1", "id": "local-1", "expected_revision": 1}, "result": "item,deleted_id,catalog_revision,request_id"}),
    }
    MarkDays {
        name: "agenda.markers", params: MarkersRequest, result: MarkersResult, handler: mark_days,
        reply: Reply::Markers, response_key: "", stream: stream::ACTIVITY,
        example: MarkersRequest { from_date: "2026-10-01".into(), to_date: "2026-10-31".into() },
        registry: json!({"params": {"from_date": "2026-10-01", "to_date": "2026-10-31"}, "result": "days,catalog_revision,today,timezone"}),
    }
    ReadReceipt {
        name: "agenda.receipt", params: Receipt, result: Option<MutationResult>, handler: read_receipt,
        reply: |receipt| Reply::Receipt { receipt }, response_key: "receipt", stream: stream::ACTIVITY,
        example: Receipt { request_id: "create-1".into() },
        registry: json!({"params": {"request_id": "create-1"}, "result": "receipt"}),
    }
    ReadSchedule {
        name: "agenda.schedule", params: TypedSchedule, result: Schedule, handler: read_schedule,
        reply: |schedule| Reply::Schedule { schedule }, response_key: "schedule", stream: stream::ACTIVITY,
        example: TypedSchedule {
            mode: ScheduleMode::Timed,
            start_text: "2026-10-27T10:00:00+01:00".into(),
            end_text: String::new(),
            timezone: "Europe/Berlin".into(),
        },
        registry: json!({"params": {
                "mode": "timed", "start_text": "2026-10-27T10:00:00+01:00", "end_text": "",
                "timezone": "Europe/Berlin",
            }, "result": "schedule"}),
    }
}
