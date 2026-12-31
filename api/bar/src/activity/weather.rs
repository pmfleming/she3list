//! The forecast of a place, with the texts that a view shows.
use serde::{Deserialize, Serialize};

use super::sky::SolarNoon;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WeatherState {
    #[serde(default)]
    pub display: Option<WeatherDisplay>,
    pub available: bool,
    pub id: String,
    pub location: String,
    pub home: bool,
    pub timezone: String,
    pub utc_offset_seconds: i32,
    pub timezone_region_ids: Vec<String>,
    pub latitude: f64,
    pub longitude: f64,
    pub condition: String,
    pub condition_code: u16,
    pub is_day: bool,
    pub temperature_c: f64,
    pub apparent_temperature_c: f64,
    pub high_c: f64,
    pub low_c: f64,
    pub precipitation_probability: u8,
    pub precipitation_mm: f64,
    pub wind_speed_kmh: f64,
    pub wind_direction_degrees: u16,
    pub wind_gust_kmh: f64,
    pub humidity_percent: u8,
    pub sunrise_unix_ms: i64,
    pub sunset_unix_ms: i64,
    pub updated_unix_ms: i64,
    pub solar_noon: Option<SolarNoon>,
    pub hourly: Vec<WeatherHour>,
    pub daily: Vec<WeatherDay>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WeatherHour {
    #[serde(default)]
    pub display: Option<HourDisplay>,
    pub time_unix_ms: i64,
    pub temperature_c: f64,
    pub precipitation_probability: u8,
    pub precipitation_mm: f64,
    pub wind_speed_kmh: f64,
    pub wind_direction_degrees: u16,
    pub condition: String,
    pub condition_code: u16,
    pub is_day: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WeatherDay {
    #[serde(default)]
    pub display: Option<DayDisplay>,
    pub date_unix_ms: i64,
    pub high_c: f64,
    pub low_c: f64,
    pub precipitation_probability: u8,
    pub condition: String,
    pub condition_code: u16,
    pub sunrise_unix_ms: i64,
    pub sunset_unix_ms: i64,
}

/// The texts and proportions of a [`WeatherState`]. A text that is empty here is absent
/// on the wire: then the daemon does not know it. Known, but without a value, is "—".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherDisplay {
    // From the forecast.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub temperature: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub apparent_temperature: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub low: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub high: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub precipitation: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wind: String,
    /// When the forecast was read.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updated: String,
    /// `night`, `storm`, `wet`, `overcast` or `clear`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub palette: String,
    /// Which of [`WeatherState::hourly`] to show, the next twelve hours at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hour_indices: Option<Vec<usize>>,

    // Also without a forecast, from the coordinates.
    /// The local time of the place.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sunrise: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sunset: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub solar_noon: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub daylight: String,
    /// Whether the sun rises and sets today.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sun_available: Option<bool>,
    /// Computed, because there is no forecast.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sun_estimated: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sun_altitude: String,
    /// Negative below the horizon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sun_altitude_degrees: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sun_peak_altitude: String,

    // The daylight or the night that is now. Absent where that has no beginning and end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_available: Option<bool>,
    /// `day` or `night`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_phase: String,
    /// The beginning is estimated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_approximate: Option<bool>,
    /// From 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_progress: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_start: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_mid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_end: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_remaining: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sky_length: String,
    /// A time of day as a part of 24 hours, for a dial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_start_clock_fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sky_end_clock_fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now_clock_fraction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HourDisplay {
    pub temperature: String,
    pub precipitation: String,
    pub time: String,
    /// Where the temperature is between the lowest and the highest of the shown hours.
    pub temperature_fraction: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayDisplay {
    pub low: String,
    pub high: String,
    pub precipitation: String,
    pub day: String,
    /// Where the lowest temperature is in the range of the week.
    pub low_fraction: f64,
    /// Which part of that range the day has.
    pub span_fraction: f64,
}
