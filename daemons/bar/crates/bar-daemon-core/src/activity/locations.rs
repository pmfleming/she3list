//! Canonical location identity/merging belongs to the producer. Consumers own
//! locale sorting, filtering and selection, not cross-source record synthesis.
use super::{
    config::WeatherConfig,
    model::{ActivityState, WeatherState, WorldClockState},
};
use crate::{
    location_place::{Place, TimezoneLinks},
    model::{LocationSource, TimezoneState},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

// Only the seed for a new catalog: afterwards Home is the catalog's own
// `weather:home` row, whatever city it holds.
pub(super) fn home_place() -> Place {
    Place {
        name: "Amsterdam".into(),
        country: "Netherlands".into(),
        region: "North Holland".into(),
        timezone: "Europe/Amsterdam".into(),
        latitude: 52.3676,
        longitude: 4.9041,
    }
}

pub(super) fn same_place(left: &Place, right: &Place) -> bool {
    left.name.eq_ignore_ascii_case(&right.name)
        && same_zone(&left.timezone, &right.timezone)
        && (left.latitude - right.latitude).abs() < 0.05
        && (left.longitude - right.longitude).abs() < 0.05
}

fn same_zone(left: &str, right: &str) -> bool {
    static LINKS: std::sync::OnceLock<TimezoneLinks> = std::sync::OnceLock::new();
    let links = LINKS.get_or_init(|| {
        let directory = std::env::var_os("TZDIR").map(std::path::PathBuf::from);
        let table = directory
            .iter()
            .map(|p| p.join("tzdata.zi"))
            .chain([
                Path::new("/etc/zoneinfo/tzdata.zi").to_owned(),
                Path::new("/usr/share/zoneinfo/tzdata.zi").to_owned(),
            ])
            .find_map(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        TimezoneLinks::from_table(&table)
    });
    left.parse::<chrono_tz::Tz>().is_ok()
        && right.parse::<chrono_tz::Tz>().is_ok()
        && matches!((links.resolve(left), links.resolve(right)), (Some(a), Some(b)) if a == b)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Location {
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
    pub place: Option<crate::location_place::Place>,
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
    pub lunar: Option<super::astronomy::LunarPhase>,
    #[serde(default)]
    pub subsolar: Option<super::astronomy::SubsolarPoint>,
}

pub(crate) fn project(activity: &ActivityState, local: &TimezoneState) -> Vec<Location> {
    project_at(activity, local, Utc::now())
}

pub(crate) fn project_at(
    activity: &ActivityState,
    local: &TimezoneState,
    instant: DateTime<Utc>,
) -> Vec<Location> {
    let mut clocks = BTreeMap::new();
    // Deterministic duplicate resolution, independent of source ordering.
    let mut ordered: Vec<_> = activity.world_clocks.iter().collect();
    ordered.sort_by(|a, b| (&a.timezone, &a.label).cmp(&(&b.timezone, &b.label)));
    for clock in ordered {
        clocks.entry(clock.timezone.as_str()).or_insert(clock);
    }
    let mut represented = BTreeSet::new();
    let mut locations = Vec::new();
    for weather in &activity.weather_locations {
        locations.push(weather_location(
            weather,
            clocks.get(weather.timezone.as_str()).copied(),
            instant,
        ));
        represented.insert(weather.timezone.as_str());
    }
    if local.accepted_location.is_some() {
        resolve_current(&mut locations, local, instant);
    }
    if local.accepted_location.is_none()
        && local.available
        && !local.timezone.is_empty()
        && !represented.contains(local.timezone.as_str())
        && !locations.iter().any(|location| location.home)
    {
        let (clock, clock_unavailable) = clock_at(&local.timezone, &local.city, instant);
        locations.push(Location {
            id: format!("local:{}", local.timezone),
            clock,
            clock_unavailable,
            home: true,
            ..Default::default()
        });
        represented.insert(local.timezone.as_str());
    }
    for (timezone, clock) in clocks {
        if !represented.contains(timezone) {
            let (clock, clock_unavailable) = clock_at(timezone, &clock.label, instant);
            locations.push(Location {
                id: format!("clock:{timezone}"),
                clock,
                clock_unavailable,
                ..Default::default()
            });
        }
    }
    for location in &mut locations {
        location.lunar = activity.lunar.clone();
    }
    locations.sort_by(|a, b| a.id.cmp(&b.id));
    locations
}

/// The row id of a current location that is not a saved city.
pub(crate) const CURRENT: &str = "current-location";
/// Label of an automatic estimate that matches no saved city. A timezone's
/// representative city is not where the user is (Cork is not Dublin).
const CURRENT_LABEL: &str = "Current location";

/// Great-circle distance in metres.
pub(super) fn distance_meters(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let (dlat, dlon) = ((b.0 - a.0).to_radians(), (b.1 - a.1).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().clamp(0.0, 1.0).asin()
}

/// How far an automatic estimate may be from a saved city and still be it:
/// the reported accuracy, at least 50 km and at most 150 km.
fn match_radius(accuracy: Option<f64>) -> f64 {
    accuracy
        .filter(|meters| meters.is_finite())
        .unwrap_or(0.0)
        .clamp(50_000.0, 150_000.0)
}

fn saved_place(row: &Location) -> Option<&Place> {
    row.place.as_ref().filter(|_| row.has_coordinates)
}

/// Mark the row that is the current location: a saved city (Home included)
/// when the accepted location resolves to one, otherwise a single
/// `current-location` row. Current is a role, not necessarily a row.
pub(crate) fn resolve_current(
    locations: &mut Vec<Location>,
    local: &TimezoneState,
    instant: DateTime<Utc>,
) {
    locations.retain(|row| row.id != CURRENT);
    for row in locations.iter_mut() {
        row.current = false;
        row.location_mode = None;
        row.location_source = None;
        row.accuracy_meters = None;
        row.verified_unix_ms = None;
    }
    let Some(fix) = &local.accepted_location else {
        return;
    };
    if clock_at(&fix.timezone, CURRENT_LABEL, instant).1
        || !(-90.0..=90.0).contains(&fix.latitude)
        || !(-180.0..=180.0).contains(&fix.longitude)
    {
        return;
    }
    let control = local.location_control.as_ref();
    let manual = control.is_some_and(|c| c.manual);
    let named = control
        .and_then(|c| c.effective_place.as_ref())
        .filter(|place| {
            manual
                && place.validate().is_ok()
                && same_zone(&place.timezone, &fix.timezone)
                && (place.latitude - fix.latitude).abs() < 0.000001
                && (place.longitude - fix.longitude).abs() < 0.000001
        });
    let index = if let Some(place) = named {
        locations
            .iter()
            .position(|row| saved_place(row).is_some_and(|saved| same_place(saved, place)))
    } else {
        let radius = match_radius(fix.accuracy_meters);
        locations
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let place = saved_place(row)?;
                let distance = distance_meters(
                    (fix.latitude, fix.longitude),
                    (place.latitude, place.longitude),
                );
                (same_zone(&place.timezone, &fix.timezone) && distance <= radius)
                    .then_some((distance, index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, index)| index)
    };
    let index = index.unwrap_or_else(|| {
        let place = named.cloned().unwrap_or_else(|| Place {
            name: CURRENT_LABEL.into(),
            country: String::new(),
            region: String::new(),
            timezone: fix.timezone.clone(),
            latitude: fix.latitude,
            longitude: fix.longitude,
        });
        let (mut clock, clock_unavailable) = clock_at(&fix.timezone, &place.name, instant);
        clock.city = place.name.clone();
        locations.push(Location {
            id: CURRENT.into(),
            clock,
            clock_unavailable,
            latitude: fix.latitude,
            longitude: fix.longitude,
            has_coordinates: true,
            place: Some(place),
            ..Default::default()
        });
        locations.len() - 1
    });
    let row = &mut locations[index];
    row.current = true;
    row.location_mode = control.map(|c| if c.manual { "manual" } else { "automatic" }.into());
    row.location_source = Some(fix.source);
    row.accuracy_meters = fix.accuracy_meters;
    row.verified_unix_ms = Some((fix.verified_at * 1000.0) as i64).filter(|ms| *ms > 0);
}

/// With no accepted and no last known location there is no best guess, so
/// the user is assumed to be at Home. Only the role moves: the system
/// timezone is never changed on an assumption.
pub(crate) fn assume_home(locations: &mut [Location]) {
    if locations.iter().any(|row| row.current) {
        return;
    }
    if let Some(home) = locations.iter_mut().find(|row| row.home) {
        home.current = true;
        home.location_mode = Some("assumed".into());
    }
}

/// The forecast an unresolved current location needs: a saved city already
/// has its own. Coordinates are rounded to two decimals (about a kilometre),
/// which is all a forecast needs and all the provider is told.
pub(crate) fn current_forecast(locations: &[Location]) -> Option<WeatherConfig> {
    let row = locations
        .iter()
        .find(|row| row.current && row.id == CURRENT)?;
    let place = row.place.as_ref()?;
    let round = |value: f64| (value * 100.0).round() / 100.0;
    Some(WeatherConfig {
        id: CURRENT.into(),
        location: place.name.clone(),
        home: false,
        latitude: round(place.latitude),
        longitude: round(place.longitude),
        timezone: place.timezone.clone(),
    })
}

/// Give the current row its weather: its own forecast when it is a saved
/// city, the current-location forecast for the same rounded place otherwise.
pub(crate) fn attach_current_weather(locations: &mut [Location], forecasts: &[WeatherState]) {
    let Some(config) = current_forecast(locations) else {
        return;
    };
    let Some(row) = locations.iter_mut().find(|row| row.id == CURRENT) else {
        return;
    };
    let weather = forecasts
        .iter()
        .find(|w| {
            w.id == CURRENT && w.latitude == config.latitude && w.longitude == config.longitude
        })
        .cloned()
        .unwrap_or_else(|| WeatherState {
            id: CURRENT.into(),
            location: config.location.clone(),
            timezone: config.timezone.clone(),
            latitude: config.latitude,
            longitude: config.longitude,
            ..Default::default()
        });
    row.has_weather = true;
    row.weather = Some(weather);
}

fn clock_at(timezone: &str, label: &str, instant: DateTime<Utc>) -> (WorldClockState, bool) {
    match WorldClockState::at(timezone, label, instant) {
        Ok(clock) => (clock, false),
        Err(_) => (
            WorldClockState {
                timezone: timezone.into(),
                label: label.into(),
                city: label.into(),
                ..Default::default()
            },
            true,
        ),
    }
}

fn weather_location(
    weather: &WeatherState,
    saved: Option<&WorldClockState>,
    instant: DateTime<Utc>,
) -> Location {
    let label = if weather.location.is_empty() {
        saved.map(|clock| clock.label.as_str()).unwrap_or("")
    } else {
        &weather.location
    };
    // Clocks are local timezone calculations, not forecast telemetry. A failed
    // first fetch has a zero offset; even a successful cached forecast can carry
    // yesterday's DST offset. Never let either overwrite the current clock.
    let (clock, clock_unavailable) = clock_at(&weather.timezone, label, instant);
    // Range checks also reject NaN and infinities. Invalid pairs become (0, 0).
    let has_coordinates =
        (-90.0..=90.0).contains(&weather.latitude) && (-180.0..=180.0).contains(&weather.longitude);
    let (latitude, longitude) = if has_coordinates {
        (weather.latitude, weather.longitude)
    } else {
        (0.0, 0.0)
    };
    Location {
        id: format!("weather:{}", weather.id),
        clock,
        clock_unavailable,
        latitude,
        longitude,
        has_coordinates,
        home: weather.home,
        has_weather: true,
        weather: Some(weather.clone()),
        // A forecast place can be the current location, like a saved city.
        place: has_coordinates.then(|| Place {
            name: label.into(),
            country: String::new(),
            region: String::new(),
            timezone: weather.timezone.clone(),
            latitude,
            longitude,
        }),
        ..Default::default()
    }
}
