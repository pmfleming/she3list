//! Places: the saved cities, where the computer is, and its time zone.
use serde::{Deserialize, Serialize};

use super::{
    ActivityState,
    sky::{LunarPhase, SubsolarPoint},
    weather::WeatherState,
};

// Closed, because a request with a misspelt field must not lose it. So a place gets no
// new field without a new version of the protocol.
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
    #[serde(default)]
    pub subtitle: String,
    pub id: String,
    #[serde(flatten)]
    pub clock: WorldClockState,
    /// Missing/invalid timezone: numeric defaults must not be presented as UTC.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clock_unavailable: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub has_coordinates: bool,
    pub home: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub current: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_source: Option<LocationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy_meters: Option<f64>,
    /// When the authority accepted the current location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_unix_ms: Option<i64>,
    /// Mode, source, accuracy and age of the current location, for details.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_detail: Option<String>,
    pub has_weather: bool,
    pub weather: Option<WeatherState>,
    pub lunar: Option<LunarPhase>,
    #[serde(default)]
    pub subsolar: Option<SubsolarPoint>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldClockState {
    #[serde(default)]
    pub clock_display: Option<ClockDisplay>,
    pub timezone: String,
    pub label: String,
    pub city: String,
    pub abbreviation: String,
    pub utc_offset_seconds: i32,
    pub timezone_region_ids: Vec<String>,
}

/// Empty, and `{}` on the wire, for an unknown time zone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockDisplay {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub offset: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogInfo {
    pub revision: u64,
    pub writable: bool,
    /// The status-bar line while saved cities cannot be changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    Ip,
    NonIp,
    Manual,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcceptedLocation {
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
    pub verified_at: f64,
    #[serde(default)]
    pub source: LocationSource,
    #[serde(default)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_location: Option<AcceptedLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_control: Option<LocationControl>,
    /// What the location authority is doing; informational, never a warning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_status: Option<String>,
    /// Why the location authority could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_error: Option<String>,
    /// The system timezone itself could not be read.
    pub error: Option<String>,
}

// Refusals name the types below, so they keep their names.

/// Looks a city up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
}

/// Saves a city.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub place: Place,
    /// [`CatalogInfo::revision`], so that nobody saves over a list that changed.
    pub revision: u64,
}

/// Removes a saved city.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// A name of the caller for this request. The same again does nothing twice.
    pub request_id: String,
    /// [`LocationControl::revision`].
    pub revision: u64,
    /// Where it is, for `location.setManual`. The other methods refuse one.
    pub place: Option<Place>,
}
