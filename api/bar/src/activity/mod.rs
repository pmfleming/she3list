//! `activity-daemon`: the agenda, places and their weather, and the time zone.
use serde::{Deserialize, Serialize};
use serde_json::json;

pub mod agenda;
pub mod calendar;
pub mod location;
pub mod sky;
pub mod weather;

use crate::{NoParams, stream};
use calendar::ActivityEvent;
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

shelllist_daemon_core::declare_api! {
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
}
