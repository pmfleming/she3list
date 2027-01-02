//! Weather units, clock labels and forecast selection are native projections.
//! The shell owns asset maps and pixel geometry only.
use super::astronomy::rounded;
use super::model::{ActivityState, WeatherState, WorldClockState, clock_at};
use crate::presentation::{number, utc_offset};
use bar_api::activity::{
    location::{ClockDisplay, Location},
    weather::{DayDisplay, HourDisplay, WeatherDisplay},
};
use chrono::{DateTime, Timelike, Utc};

fn local(ms: i64, zone: &str, format: &str) -> String {
    let Some(instant) = DateTime::from_timestamp_millis(ms).filter(|_| ms > 0) else {
        return "—".into();
    };
    zone.parse::<chrono_tz::Tz>()
        .ok()
        .map(|tz| instant.with_timezone(&tz).format(format).to_string())
        .unwrap_or_else(|| "—".into())
}
fn fraction(value: f64, low: f64, high: f64) -> f64 {
    if value.is_finite() {
        (value - low) / (high - low).max(1.0)
    } else {
        0.0
    }
}
fn bounds(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values
        .filter(|v| v.is_finite())
        .fold(None, |range, value| {
            let (low, high) = range.unwrap_or((value, value));
            Some((value.min(low), value.max(high)))
        })
        .unwrap_or((0.0, 1.0))
}
fn palette(code: u16, day: bool) -> &'static str {
    if !day {
        "night"
    } else if code >= 95 {
        "storm"
    } else if (51..=67).contains(&code) || (80..=86).contains(&code) {
        "wet"
    } else if matches!(code, 3 | 45 | 48) {
        "overcast"
    } else {
        "clear"
    }
}
fn forecast(weather: &mut WeatherState, now: i64) -> Vec<usize> {
    let indices: Vec<_> = weather
        .hourly
        .iter()
        .enumerate()
        .filter(|(_, h)| h.time_unix_ms >= now.saturating_sub(900_000))
        .map(|(i, _)| i)
        // The chart is labelled "Next 12 hours"; expired hours are never shown.
        .take(12)
        .collect();
    let (low, high) = bounds(indices.iter().map(|i| weather.hourly[*i].temperature_c));
    for hour in &mut weather.hourly {
        hour.display = Some(HourDisplay {
            temperature: number(hour.temperature_c, "°"),
            precipitation: number(f64::from(hour.precipitation_probability), "%"),
            time: local(hour.time_unix_ms, &weather.timezone, "%H:%M"),
            temperature_fraction: fraction(hour.temperature_c, low, high),
        });
    }
    let (low, _) = bounds(weather.daily.iter().take(7).map(|d| d.low_c));
    let (_, high) = bounds(weather.daily.iter().take(7).map(|d| d.high_c));
    for day in &mut weather.daily {
        day.display = Some(DayDisplay {
            low: number(day.low_c, "°"),
            high: number(day.high_c, "°"),
            precipitation: number(f64::from(day.precipitation_probability), "%"),
            day: local(day.date_unix_ms, &weather.timezone, "%a").to_uppercase(),
            low_fraction: fraction(day.low_c, low, high),
            span_fraction: fraction(day.high_c - day.low_c, 0.0, high - low),
        });
    }
    indices
}
const DAY_MS: i64 = 86_400_000;

fn duration(ms: i64) -> String {
    let minutes = (ms.max(0) as f64 / 60_000.0).round() as u64;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    }
}
/// Local time of day as a fraction of 24 hours, for a dial; the shell owns the angle.
fn clock_fraction(ms: i64, zone: &str) -> f64 {
    zone.parse::<chrono_tz::Tz>()
        .ok()
        .and_then(|tz| Some(DateTime::from_timestamp_millis(ms)?.with_timezone(&tz)))
        .map_or(0.0, |time| {
            rounded(f64::from(time.num_seconds_from_midnight()) / 86_400.0, 6)
        })
}

/// The daylight or night span that contains `now`, from the provider's daily
/// sunrise/sunset list. Before the first sunrise, the previous sunset is not
/// fetched; it is estimated as that day's sunset minus 24 hours.
struct SkySpan {
    day: bool,
    start: i64,
    end: i64,
    approximate: bool,
}
fn provider_days(weather: &WeatherState) -> Vec<(i64, i64)> {
    let mut days: Vec<(i64, i64)> = weather
        .daily
        .iter()
        .map(|day| (day.sunrise_unix_ms, day.sunset_unix_ms))
        .collect();
    if days.is_empty() {
        days.push((weather.sunrise_unix_ms, weather.sunset_unix_ms));
    }
    days
}
/// Sunrise and sunset computed from coordinates, yesterday to the day after
/// tomorrow: enough for any span containing `now`.
fn computed_days(weather: &WeatherState, zone: chrono_tz::Tz, now: i64) -> Vec<(i64, i64)> {
    let Some(today) =
        DateTime::from_timestamp_millis(now).map(|t| t.with_timezone(&zone).date_naive())
    else {
        return Vec::new();
    };
    (-1..=2)
        .filter_map(|offset| {
            let date = today.checked_add_signed(chrono::Duration::days(offset))?;
            super::astronomy::sun_times(weather.latitude, weather.longitude, date, zone)
        })
        .collect()
}
fn sky_span(mut days: Vec<(i64, i64)>, now: i64) -> Option<SkySpan> {
    // Polar or malformed days have no sunrise/sunset pair to bound a span.
    days.retain(|(rise, set)| *rise > 0 && (1..=DAY_MS).contains(&(set - rise)));
    days.sort_unstable();
    let mut events: Vec<(i64, bool)> = days
        .iter()
        .flat_map(|(rise, set)| [(*rise, true), (*set, false)])
        .collect();
    let first = *days.first()?;
    events.insert(0, (first.1 - DAY_MS, false));
    let index = events.iter().rposition(|(at, _)| *at <= now)?;
    let ((start, day), (end, _)) = (events[index], *events.get(index + 1)?);
    // A span longer than a day means a gap in stale or partial provider data.
    (end - start <= DAY_MS).then_some(SkySpan {
        day,
        start,
        end,
        approximate: index == 0,
    })
}
fn sky(weather: &WeatherState, days: Vec<(i64, i64)>, now: i64, display: &mut WeatherDisplay) {
    let zone = &weather.timezone;
    if let Some((altitude, peak)) =
        super::astronomy::sun_altitude(weather.latitude, weather.longitude, now)
    {
        display.sun_altitude = number(altitude.max(0.0), "°");
        display.sun_altitude_degrees = Some(rounded(altitude, 1));
        display.sun_peak_altitude = number(peak.max(0.0), "°");
    }
    let span = sky_span(days, now);
    display.sky_available = Some(span.is_some());
    let Some(span) = span else {
        return;
    };
    let length = span.end - span.start;
    let progress = ((now - span.start) as f64 / length as f64).clamp(0.0, 1.0);
    display.sky_phase = if span.day { "day" } else { "night" }.into();
    display.sky_approximate = Some(span.approximate);
    display.sky_progress = Some(rounded(progress, 4));
    display.sky_start = local(span.start, zone, "%H:%M");
    display.sky_mid = local(span.start + length / 2, zone, "%H:%M");
    display.sky_end = local(span.end, zone, "%H:%M");
    display.sky_remaining = duration(span.end - now);
    display.sky_length = duration(length);
    display.sky_start_clock_fraction = Some(clock_fraction(span.start, zone));
    display.sky_end_clock_fraction = Some(clock_fraction(span.end, zone));
    display.now_clock_fraction = Some(clock_fraction(now, zone));
}
/// Day length, sunrise, sunset and the sun's position need no provider: with
/// the forecast unavailable they are computed from the place's coordinates.
fn computed_sun(weather: &WeatherState, now: i64) -> WeatherDisplay {
    let Ok(zone) = weather.timezone.parse::<chrono_tz::Tz>() else {
        return WeatherDisplay::default();
    };
    if !(-90.0..=90.0).contains(&weather.latitude) || !(-180.0..=180.0).contains(&weather.longitude)
    {
        return WeatherDisplay::default();
    }
    let days = computed_days(weather, zone, now);
    let today = DateTime::from_timestamp_millis(now)
        .map(|t| t.with_timezone(&zone).date_naive())
        .and_then(|date| {
            super::astronomy::sun_times(weather.latitude, weather.longitude, date, zone)
        });
    let zone_name = &weather.timezone;
    let (sunrise, sunset, noon, daylight) = match today {
        Some((rise, set)) => (
            local(rise, zone_name, "%H:%M"),
            local(set, zone_name, "%H:%M"),
            local(rise + (set - rise) / 2, zone_name, "%H:%M"),
            duration(set - rise),
        ),
        None => ("—".into(), "—".into(), "—".into(), "—".into()),
    };
    let mut display = WeatherDisplay {
        sun_estimated: Some(true),
        sun_available: Some(today.is_some()),
        sunrise,
        sunset,
        solar_noon: noon,
        daylight,
        time: local(now, zone_name, "%H:%M"),
        ..Default::default()
    };
    sky(weather, days, now, &mut display);
    display
}
fn weather(weather: &mut WeatherState, now: i64) {
    weather.solar_noon = weather
        .available
        .then(|| {
            super::astronomy::solar_noon(
                weather.sunrise_unix_ms,
                weather.sunset_unix_ms,
                now,
                &weather.timezone,
            )
        })
        .flatten();
    if !weather.available {
        weather.display = Some(computed_sun(weather, now));
        return;
    }
    let indices = forecast(weather, now);
    let sun_valid = weather.sunrise_unix_ms > 0 && weather.sunset_unix_ms > weather.sunrise_unix_ms;
    let daylight = if sun_valid {
        weather
            .sunset_unix_ms
            .saturating_sub(weather.sunrise_unix_ms)
    } else {
        0
    };
    let compass = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"]
        [((f64::from(weather.wind_direction_degrees % 360) / 45.0).round() as usize) % 8];
    let clock = |ms| local(ms, &weather.timezone, "%H:%M");
    let sun = |text: String| if sun_valid { text } else { "—".into() };
    let mut display = WeatherDisplay {
        temperature: number(weather.temperature_c, "°"),
        apparent_temperature: number(weather.apparent_temperature_c, "°"),
        low: number(weather.low_c, "°"),
        high: number(weather.high_c, "°"),
        precipitation: number(f64::from(weather.precipitation_probability), "%"),
        wind: format!("{compass} {}", number(weather.wind_speed_kmh, " km/h")),
        time: clock(now),
        updated: clock(weather.updated_unix_ms),
        sunrise: sun(clock(weather.sunrise_unix_ms)),
        sunset: sun(clock(weather.sunset_unix_ms)),
        solar_noon: weather
            .solar_noon
            .as_ref()
            .map_or_else(|| "—".into(), |noon| clock(noon.unix_ms)),
        daylight: sun(duration(daylight)),
        sun_available: Some(sun_valid),
        hour_indices: Some(indices),
        palette: palette(weather.condition_code, weather.is_day).into(),
        ..Default::default()
    };
    sky(weather, provider_days(weather), now, &mut display);
    weather.display = Some(display);
}

pub(super) fn clock_display(now: DateTime<chrono_tz::Tz>, offset: i32) -> Option<ClockDisplay> {
    Some(ClockDisplay {
        time: now.format("%H:%M").to_string(),
        date: now.format("%A, %-d %B %Y").to_string(),
        offset: utc_offset(offset),
    })
}
fn refresh_clock(clock: &mut WorldClockState, now: DateTime<Utc>) -> bool {
    if let Ok(mut next) = clock_at(&clock.timezone, &clock.label, now) {
        // A named place is not necessarily the IANA zone's representative city.
        next.city.clone_from(&clock.city);
        *clock = next;
        true
    } else {
        clock.clock_display = Some(ClockDisplay::default());
        false
    }
}
pub(crate) fn update(state: &mut ActivityState, now: DateTime<Utc>) {
    // The night side moves with the minute clock, unlike the daily lunar phase.
    state.subsolar = super::astronomy::subsolar(now.timestamp_millis());
    for clock in &mut state.world_clocks {
        refresh_clock(clock, now);
    }
    for value in std::iter::once(&mut state.weather).chain(&mut state.weather_locations) {
        weather(value, now.timestamp_millis());
    }
    for location in &mut state.locations {
        location.subsolar.clone_from(&state.subsolar);
        location.clock_unavailable = !refresh_clock(&mut location.clock, now);
        if let Some(value) = &mut location.weather {
            weather(value, now.timestamp_millis());
        }
        location.subtitle = subtitle(location);
        location.location_detail = location_detail(location, now.timestamp_millis());
    }
}
/// The short list subtitle: the row's role, then its zone.
fn subtitle(location: &Location) -> String {
    let zone = if location.clock_unavailable || location.clock.timezone.is_empty() {
        "Timezone unavailable"
    } else {
        &location.clock.timezone
    };
    match (location.current, location.home) {
        (true, true) => "Home · Current".into(),
        (true, false) => format!("Current · {zone}"),
        _ => zone.into(),
    }
}
/// How the current location is known: mode, source, accuracy and age.
fn location_detail(location: &Location, now: i64) -> Option<String> {
    use crate::model::LocationSource;
    if !location.current {
        return None;
    }
    let mode = location.location_mode.as_deref();
    if mode == Some("assumed") {
        return Some("Assumed at Home · current location not known".into());
    }
    let mut parts = Vec::new();
    match mode {
        Some("automatic") => parts.push("Automatic".to_string()),
        Some("manual") => parts.push("Set manually".to_string()),
        Some("last_known") => parts.push("Last known".to_string()),
        _ => {}
    }
    let source = match location.location_source {
        Some(LocationSource::Manual) if mode == Some("automatic") => {
            Some("last manual location until a fresh estimate")
        }
        Some(LocationSource::Manual) => None,
        Some(LocationSource::Ip) => Some("IP estimate"),
        Some(LocationSource::NonIp) => Some("network estimate"),
        _ => Some("estimate, source unknown"),
    };
    parts.extend(source.map(str::to_string));
    if location.location_source != Some(LocationSource::Manual)
        && let Some(distance) = location.accuracy_meters.and_then(accuracy)
    {
        parts.push(format!("accurate to ~{distance}"));
    }
    if let Some(verified) = location.verified_unix_ms {
        parts.push(age(now.saturating_sub(verified)));
    }
    Some(parts.join(" · "))
}
fn age(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}
fn accuracy(meters: f64) -> Option<String> {
    if !meters.is_finite() || meters < 0.0 {
        return None;
    }
    Some(if meters < 1000.0 {
        number(meters, " m")
    } else if meters < 10000.0 {
        format!(
            "{} km",
            crate::presentation::measurement(meters / 1000.0, "")?.trim_end_matches(".0")
        )
    } else {
        number(meters / 1000.0, " km")
    })
}
pub(super) fn next_minute(now: DateTime<Utc>) -> std::time::Duration {
    std::time::Duration::from_millis(
        60_000 - u64::from(now.second()) * 1000 - u64::from(now.timestamp_subsec_millis()),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Location, local, location_detail, next_minute, palette, subtitle, update, weather,
    };
    use crate::activity::model::{
        ActivityState, WeatherDay, WeatherHour, WeatherState, WorldClockState,
    };
    use crate::model::LocationSource;
    use chrono::{TimeZone, Utc};
    #[test]
    fn hourly_window_and_chart_ranges_share_one_observation_instant() {
        let instant = Utc.with_ymd_and_hms(2026, 3, 29, 1, 30, 0).unwrap();
        let now = instant.timestamp_millis();
        let mut projected = WeatherState {
            available: true,
            timezone: "Europe/Amsterdam".into(),
            temperature_c: -1.5,
            wind_direction_degrees: 360,
            wind_speed_kmh: 12.5,
            sunrise_unix_ms: now,
            sunset_unix_ms: now + 43_200_000,
            hourly: (0..13)
                .map(|i| WeatherHour {
                    time_unix_ms: now - 1_800_000 + i * 3_600_000,
                    temperature_c: i as f64 - 4.0,
                    ..Default::default()
                })
                .collect(),
            daily: vec![
                WeatherDay {
                    low_c: -4.0,
                    high_c: 4.0,
                    ..Default::default()
                },
                WeatherDay {
                    low_c: 0.0,
                    high_c: 12.0,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let allocation = projected.hourly.as_ptr();
        weather(&mut projected, now);
        assert_eq!(projected.hourly.as_ptr(), allocation);
        assert_eq!(projected.display.as_ref().unwrap().temperature, "-1°");
        assert_eq!(projected.display.as_ref().unwrap().wind, "N 13 km/h");
        assert_eq!(projected.display.as_ref().unwrap().daylight, "12 h 00 min");
        assert_eq!(projected.display.as_ref().unwrap().sunrise, "03:30");
        assert_eq!(next_minute(instant), std::time::Duration::from_secs(60));
        assert_eq!(local(now, "invalid", "%H:%M"), "—");
        assert_eq!(
            projected.display.as_ref().unwrap().hour_indices,
            Some(vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
            "the next 12 hours, as labelled"
        );
        assert_eq!(
            projected.hourly[1]
                .display
                .as_ref()
                .unwrap()
                .temperature_fraction,
            0.0
        );
        assert_eq!(
            projected.hourly[12]
                .display
                .as_ref()
                .unwrap()
                .temperature_fraction,
            1.0
        );
        assert_eq!(
            projected.hourly[4].display.as_ref().unwrap().temperature,
            "0°"
        );
        assert_eq!(
            projected.daily[0].display.as_ref().unwrap().span_fraction,
            0.5
        );
        assert_eq!(
            projected.daily[1].display.as_ref().unwrap().low_fraction,
            0.25
        );
        projected.sunset_unix_ms = 0;
        projected.hourly[0].temperature_c = f64::NAN;
        weather(&mut projected, now + 100_000_000);
        assert_eq!(projected.display.as_ref().unwrap().daylight, "—");
        assert_eq!(
            projected.hourly[0]
                .display
                .as_ref()
                .unwrap()
                .temperature_fraction,
            0.0
        );
        assert_eq!(
            projected.display.as_ref().unwrap().hour_indices,
            Some(vec![]),
            "expired hours are never shown as a forecast"
        );
        for (code, day, expected) in [
            (0, false, "night"),
            (95, true, "storm"),
            (51, true, "wet"),
            (80, true, "wet"),
            (45, true, "overcast"),
            (0, true, "clear"),
        ] {
            assert_eq!(palette(code, day), expected);
        }
        projected.available = false;
        weather(&mut projected, now);
        // No forecast: the sun is still computed, nothing else is invented.
        assert_eq!(
            projected.display.as_ref().unwrap().sun_estimated,
            Some(true)
        );
        assert!(projected.display.as_ref().unwrap().temperature.is_empty());
        projected.timezone = "invalid".into();
        weather(&mut projected, now);
        assert_eq!(projected.display, Some(Default::default()));
        assert!(projected.solar_noon.is_none());
    }
    #[test]
    fn sky_follows_day_and_night_including_the_estimated_previous_sunset() {
        let utc = |d, h, m| {
            Utc.with_ymd_and_hms(2026, 11, d, h, m, 0)
                .unwrap()
                .timestamp_millis()
        };
        // Amsterdam, CET: 16 Nov rises 07:58 and sets 16:47; 17 Nov rises 08:00.
        let mut projected = WeatherState {
            available: true,
            timezone: "Europe/Amsterdam".into(),
            latitude: 52.37,
            longitude: 4.90,
            sunrise_unix_ms: utc(16, 6, 58),
            sunset_unix_ms: utc(16, 15, 47),
            daily: vec![
                WeatherDay {
                    sunrise_unix_ms: utc(16, 6, 58),
                    sunset_unix_ms: utc(16, 15, 47),
                    ..Default::default()
                },
                WeatherDay {
                    sunrise_unix_ms: utc(17, 7, 0),
                    sunset_unix_ms: utc(17, 15, 46),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let display = |state: &WeatherState| state.display.clone().unwrap();

        weather(&mut projected, utc(16, 12, 10));
        assert_eq!(display(&projected).sky_phase, "day");
        assert_eq!(display(&projected).sky_start, "07:58");
        assert_eq!(display(&projected).sky_mid, "12:22");
        assert_eq!(display(&projected).sky_end, "16:47");
        assert_eq!(display(&projected).sky_remaining, "3 h 37 min");
        assert_eq!(display(&projected).sky_length, "8 h 49 min");
        assert_eq!(display(&projected).sky_approximate, Some(false));
        let progress = display(&projected).sky_progress.unwrap();
        assert!((progress - 312.0 / 529.0).abs() < 1e-4);
        assert_eq!(display(&projected).sun_altitude, "18°");
        assert_eq!(display(&projected).sun_peak_altitude, "19°");
        let start = display(&projected).sky_start_clock_fraction.unwrap();
        assert!((start - (7.0 + 58.0 / 60.0) / 24.0).abs() < 1e-6);

        weather(&mut projected, utc(16, 20, 40));
        assert_eq!(display(&projected).sky_phase, "night");
        assert_eq!(display(&projected).sky_start, "16:47");
        assert_eq!(display(&projected).sky_mid, "00:23");
        assert_eq!(display(&projected).sky_end, "08:00");
        assert_eq!(display(&projected).sky_length, "15 h 13 min");
        assert_eq!(display(&projected).sky_remaining, "10 h 20 min");
        assert_eq!(
            display(&projected).sun_altitude,
            "0°",
            "below the horizon is not negative"
        );
        assert!(display(&projected).sun_altitude_degrees.unwrap() < -30.0);

        weather(&mut projected, utc(16, 4, 30));
        assert_eq!(display(&projected).sky_phase, "night");
        assert_eq!(display(&projected).sky_approximate, Some(true));
        assert_eq!(display(&projected).sky_start, "16:47");
        assert_eq!(display(&projected).sky_remaining, "2 h 28 min");

        weather(&mut projected, utc(17, 15, 30));
        assert_eq!(display(&projected).sky_remaining, "16 min");
        weather(&mut projected, utc(17, 20, 0));
        assert_eq!(
            display(&projected).sky_available,
            Some(false),
            "no sunrise follows the data"
        );
        assert_eq!(display(&projected).sky_phase, "");

        projected.daily[1].sunrise_unix_ms = utc(18, 7, 1);
        projected.daily[1].sunset_unix_ms = utc(18, 15, 45);
        weather(&mut projected, utc(17, 12, 0));
        assert_eq!(
            display(&projected).sky_available,
            Some(false),
            "a missing day is a gap"
        );

        projected.daily.clear();
        projected.sunrise_unix_ms = 0;
        weather(&mut projected, utc(16, 12, 10));
        assert_eq!(
            display(&projected).sky_available,
            Some(false),
            "polar day has no span"
        );
        assert_eq!(display(&projected).sun_altitude, "18°");
    }
    #[test]
    fn clock_projection_preserves_named_places_and_handles_dst_and_unknown_zones() {
        let before = Utc.with_ymd_and_hms(2026, 3, 29, 0, 59, 59).unwrap();
        let mut state = ActivityState {
            locations: vec![Location {
                id: "city".into(),
                clock: WorldClockState {
                    timezone: "Europe/Amsterdam".into(),
                    label: "Haarlem".into(),
                    city: "Haarlem".into(),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        update(&mut state, before);
        assert_eq!(
            state.locations[0]
                .clock
                .clock_display
                .as_ref()
                .unwrap()
                .time,
            "01:59"
        );
        assert_eq!(next_minute(before), std::time::Duration::from_secs(1));
        update(&mut state, before + chrono::Duration::seconds(1));
        assert_eq!(
            state.locations[0]
                .clock
                .clock_display
                .as_ref()
                .unwrap()
                .time,
            "03:00"
        );
        assert_eq!(
            state.locations[0]
                .clock
                .clock_display
                .as_ref()
                .unwrap()
                .offset,
            "UTC+2"
        );
        assert_eq!(state.locations[0].clock.city, "Haarlem");
        state.locations[0].clock.timezone = "invalid".into();
        update(&mut state, before);
        assert!(state.locations[0].clock_unavailable);
        assert_eq!(state.locations[0].subtitle, "Timezone unavailable");
        assert_eq!(
            state.locations[0].clock.clock_display,
            Some(Default::default())
        );
    }
    #[test]
    fn sun_and_sky_survive_an_unavailable_forecast() {
        let now = Utc
            .with_ymd_and_hms(2026, 11, 16, 11, 10, 0)
            .unwrap()
            .timestamp_millis();
        let mut offline = WeatherState {
            available: false,
            error: Some("request Open-Meteo forecast".into()),
            timezone: "Europe/Amsterdam".into(),
            latitude: 52.37,
            longitude: 4.90,
            ..Default::default()
        };
        weather(&mut offline, now);
        let display = offline.display.clone().unwrap();
        assert_eq!(display.sun_estimated, Some(true));
        assert_eq!(display.sun_available, Some(true));
        // Published almanac times for that day: 08:01 and 16:46.
        let minutes = |text: &str| {
            let (h, m) = text.split_once(':').unwrap();
            h.parse::<i64>().unwrap() * 60 + m.parse::<i64>().unwrap()
        };
        assert!((minutes(&display.sunrise) - (8 * 60 + 1)).abs() <= 3);
        assert!((minutes(&display.sunset) - (16 * 60 + 46)).abs() <= 3);
        assert_eq!(display.sky_phase, "day");
        assert_eq!(display.sky_available, Some(true));
        assert!(display.daylight.starts_with("8 h"));
        assert!(display.sun_altitude_degrees.unwrap() > 15.0);
        // Polar night has no sunrise, but the sun's altitude is still known.
        offline.latitude = 78.22;
        offline.longitude = 15.65;
        offline.timezone = "Arctic/Longyearbyen".into();
        weather(&mut offline, now);
        assert_eq!(offline.display.as_ref().unwrap().sun_available, Some(false));
        assert_eq!(offline.display.as_ref().unwrap().sunrise, "—");
        assert!(
            offline
                .display
                .as_ref()
                .unwrap()
                .sun_altitude_degrees
                .unwrap()
                < 0.0
        );
    }
    #[test]
    fn subtitles_stay_short_and_details_say_how_the_location_is_known() {
        let now = 1_766_400_000_000;
        let mut city = Location {
            current: true,
            clock: WorldClockState {
                timezone: "Etc/UTC".into(),
                ..Default::default()
            },
            location_mode: Some("automatic".into()),
            location_source: Some(LocationSource::Ip),
            verified_unix_ms: Some(now - 12 * 60_000),
            ..Default::default()
        };
        assert_eq!(subtitle(&city), "Current · Etc/UTC");
        assert_eq!(
            location_detail(&city, now).as_deref(),
            Some("Automatic · IP estimate · 12 min ago")
        );
        for (meters, label) in [
            (0.0, "0 m"),
            (1250.0, "1.3 km"),
            (1000.0, "1 km"),
            (26000.0, "26 km"),
        ] {
            city.accuracy_meters = Some(meters);
            assert_eq!(
                location_detail(&city, now).unwrap(),
                format!("Automatic · IP estimate · accurate to ~{label} · 12 min ago")
            );
        }
        for meters in [f64::NAN, -1.0, f64::INFINITY] {
            city.accuracy_meters = Some(meters);
            assert_eq!(
                location_detail(&city, now).unwrap(),
                "Automatic · IP estimate · 12 min ago"
            );
        }
        city.accuracy_meters = None;
        for (source, label) in [
            (
                Some(LocationSource::Manual),
                "last manual location until a fresh estimate",
            ),
            (Some(LocationSource::NonIp), "network estimate"),
            (None, "estimate, source unknown"),
        ] {
            city.location_source = source;
            assert_eq!(
                location_detail(&city, now).unwrap(),
                format!("Automatic · {label} · 12 min ago")
            );
        }
        city.location_source = Some(LocationSource::Manual);
        city.location_mode = Some("manual".into());
        city.accuracy_meters = Some(5.0);
        for (age, label) in [
            (0, "just now"),
            (59_999, "just now"),
            (3 * 3_600_000, "3 h ago"),
            (49 * 3_600_000, "2 d ago"),
        ] {
            city.verified_unix_ms = Some(now - age);
            assert_eq!(
                location_detail(&city, now).unwrap(),
                format!("Set manually · {label}")
            );
        }
        city.home = true;
        assert_eq!(subtitle(&city), "Home · Current");
        city.current = false;
        assert_eq!(subtitle(&city), "Etc/UTC");
        assert_eq!(location_detail(&city, now), None);
    }
}
