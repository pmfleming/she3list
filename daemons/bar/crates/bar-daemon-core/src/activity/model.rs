use anyhow::{Context, Result};
use chrono::{DateTime, Offset, Utc};
use chrono_tz::Tz;

pub(crate) use bar_api::activity::{
    ActivitySourceState, ActivityState,
    calendar::{ActivityDay, ActivityEvent, ActivityRange, TodoItem},
    location::WorldClockState,
    weather::{WeatherDay, WeatherHour, WeatherState},
};

pub(super) fn chronological(event: &ActivityEvent, other: &ActivityEvent) -> std::cmp::Ordering {
    (event.start_unix_ms, event.end_unix_ms, &event.id).cmp(&(
        other.start_unix_ms,
        other.end_unix_ms,
        &other.id,
    ))
}

pub(super) fn clock(timezone: &str, label: &str) -> Result<WorldClockState> {
    clock_at(timezone, label, Utc::now())
}

pub(super) fn clock_at(
    timezone: &str,
    label: &str,
    instant: DateTime<Utc>,
) -> Result<WorldClockState> {
    let zone: Tz = timezone
        .parse()
        .with_context(|| format!("parse world-clock timezone {timezone}"))?;
    let now = instant.with_timezone(&zone);
    let city = timezone
        .rsplit('/')
        .next()
        .unwrap_or(timezone)
        .replace('_', " ");
    let utc_offset_seconds = now.offset().fix().local_minus_utc();
    Ok(WorldClockState {
        clock_display: super::presentation::clock_display(now, utc_offset_seconds),
        timezone: timezone.into(),
        label: if label.is_empty() {
            city.clone()
        } else {
            label.into()
        },
        city,
        abbreviation: now.format("%Z").to_string(),
        utc_offset_seconds,
        timezone_region_ids: crate::timezone_regions::ids_for_offset(utc_offset_seconds, instant),
    })
}
