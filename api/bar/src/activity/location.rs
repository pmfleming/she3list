//! Places: the saved cities, where the computer is, and its time zone.
//!
//! [`Place`], [`AcceptedLocation`] and [`LocationControl`] are also what the location service
//! of the system says over D-Bus, and a [`Place`] and a [`ControlRequest`] what it is told. Their names
//! are part of that.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{
    ActivityState, EFFECT, READ, examples,
    sky::{LunarPhase, SubsolarPoint},
    weather::WeatherState,
};
use crate::published::Published;

// Closed, because the location service must not lose a misspelt field of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub name: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub region: String,
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub subtitle: String,
    pub id: String,
    pub clock: WorldClockState,
    /// Missing/invalid timezone: numeric defaults must not be presented as UTC.
    pub clock_unavailable: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub has_coordinates: bool,
    pub home: bool,
    pub current: bool,
    pub removable: bool,
    pub place: Option<Place>,
    pub location_mode: Option<String>,
    pub location_source: Option<LocationSource>,
    pub accuracy_meters: Option<f64>,
    /// When the authority accepted the current location.
    pub verified_unix_ms: Option<i64>,
    /// Mode, source, accuracy and age of the current location, for details.
    pub location_detail: Option<String>,
    pub has_weather: bool,
    pub weather: Option<WeatherState>,
    pub lunar: Option<LunarPhase>,
    pub subsolar: Option<SubsolarPoint>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldClockState {
    pub clock_display: Option<ClockDisplay>,
    pub timezone: String,
    pub label: String,
    pub city: String,
    pub abbreviation: String,
    pub utc_offset_seconds: i32,
    pub timezone_region_ids: Vec<String>,
}

/// Its texts are empty for an unknown time zone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockDisplay {
    pub time: String,
    pub date: String,
    pub offset: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogInfo {
    pub revision: u64,
    pub writable: bool,
    /// The status-bar line while saved cities cannot be changed.
    pub status: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    Ip,
    NonIp,
    Manual,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcceptedLocation {
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
    pub verified_at: f64,
    pub source: LocationSource,
    pub accuracy_meters: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocationControl {
    pub available: bool,
    pub revision: u64,
    pub manual: bool,
    pub paused: bool,
    pub uncertain: bool,
    pub effective_place: Option<Place>,
    pub operation_id: Option<String>,
    pub operation_status: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TimezoneState {
    pub available: bool,
    pub timezone: String,
    pub city: String,
    pub abbreviation: String,
    pub utc_offset_seconds: i32,
    pub timezone_region_ids: Vec<String>,
    pub accepted_location: Option<AcceptedLocation>,
    pub location_control: Option<LocationControl>,
    /// What the location authority is doing; informational, never a warning.
    pub location_status: Option<String>,
    /// Why the location authority could not be read.
    pub location_error: Option<String>,
    /// The system timezone itself could not be read.
    pub error: Option<String>,
}

/// Looks a city up. It has 2 to 120 characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    pub query: String,
}

/// Saves a city.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Add {
    pub place: Place,
    /// [`CatalogInfo::revision`], so that nobody saves over a list that changed.
    pub revision: u64,
}

/// Removes a saved city.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remove {
    pub id: String,
    /// [`CatalogInfo::revision`].
    pub revision: u64,
}

/// Which city was added or removed, and the list after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub activity: ActivityState,
}

/// Changes how the computer knows where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlRequest {
    /// A name of the caller for this request. The same again does nothing twice.
    pub request_id: String,
    /// [`LocationControl::revision`].
    pub revision: u64,
}

/// The same, with where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManualRequest {
    pub request_id: String,
    pub revision: u64,
    pub place: Place,
}

/// Why no city was looked up. While another search goes on, and half a second after it, the
/// daemon is busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSearched {
    /// The service on the internet does not answer, or not as it should.
    Unreachable,
}

/// Why the saved cities stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSaved {
    /// The list is another one than that of this revision.
    Changed,
    /// There is no such city, or no more.
    NotFound,
    /// It is the home, or where the computer is. These are not removed.
    Protected,
    /// There are 32.
    Full,
    /// The disk is full.
    DiskFull,
    /// The store is not open. The daemon tries again by itself.
    Unavailable,
}

/// Why the location service does not say or change where the computer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotLocated {
    /// It does not run, or there is none.
    NotRunning,
    /// The rules of the system do not let this session ask it.
    NotAllowed,
    /// It is at another revision, because something changed meanwhile.
    Changed,
    /// It changes nothing by itself any more, because it does not know what became of a change.
    /// [`ResumeLocation`] makes it go on.
    Paused,
}

/// It waits for a service on the internet.
const SEARCH: MethodPolicy = MethodPolicy {
    ack_budget_ms: 15_000,
    ..READ
};
/// The location service asks others where the computer is before it answers.
const CONTROL: MethodPolicy = MethodPolicy {
    ack_budget_ms: 60_000,
    ..EFFECT
};

fn request() -> ControlRequest {
    ControlRequest {
        request_id: "1".into(),
        revision: 1,
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::ActivityDaemon];
    table: 8;
    methods {
        SearchLocations {
            name: "locations.search", params: Search, result: Vec<Place>, refuses: NotSearched,
            handler: search_locations, policy: SEARCH,
            example: Search { query: "Lisbon".into() }, result_example: vec![examples::place()],
        }
        /// A city that is saved already is not saved again, and that is no refusal.
        AddLocation {
            name: "locations.add", params: Add, result: Saved, refuses: NotSaved,
            handler: add_location, policy: EFFECT,
            example: Add { place: examples::place(), revision: 1 },
            result_example: Saved { id: "city:1".into(), activity: examples::activity() },
        }
        RemoveLocation {
            name: "locations.remove", params: Remove, result: Saved, refuses: NotSaved,
            handler: remove_location, policy: EFFECT,
            example: Remove { id: "city:1".into(), revision: 1 },
        }
        LocationStatus {
            name: "location.status", params: (), result: LocationControl, refuses: NotLocated,
            handler: location_status, policy: READ, example: (),
            result_example: examples::location_control(),
        }
        SetManualLocation {
            name: "location.setManual", params: ManualRequest, result: LocationControl,
            refuses: NotLocated, handler: set_manual_location, policy: CONTROL,
            example: ManualRequest {
                request_id: "1".into(), revision: 1, place: examples::place(),
            },
        }
        ReturnToAutomaticLocation {
            name: "location.returnToAutomatic", params: ControlRequest, result: LocationControl,
            refuses: NotLocated, handler: return_to_automatic_location, policy: CONTROL,
            example: request(),
        }
        DetectLocation {
            name: "location.detect", params: ControlRequest, result: LocationControl,
            refuses: NotLocated, handler: detect_location, policy: CONTROL, example: request(),
        }
        ResumeLocation {
            name: "location.resume", params: ControlRequest, result: LocationControl,
            refuses: NotLocated, handler: resume_location, policy: CONTROL, example: request(),
        }
    }
    streams {
        TimezoneChanged {
            name: "timezone.changed", state: Published<TimezoneState>, handler: timezone_changed,
            example: Published::example(examples::timezone()),
        }
    }
}
