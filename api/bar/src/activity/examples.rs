//! Made-up values with every optional part present and hardly two numbers alike.
use super::{
    ActivitySnapshot, ActivitySourceState, ActivityState,
    agenda::{self, Cursor, ItemKind},
    calendar::{ActivityDay, ActivityEvent, ActivityRange, TodoItem},
    location::{
        AcceptedLocation, CatalogInfo, ClockDisplay, Location, LocationControl, LocationSource,
        Place, TimezoneState, WorldClockState,
    },
    sky::{LunarPhase, LunarPhaseName, SolarNoon, SubsolarPoint},
    weather::{DayDisplay, HourDisplay, WeatherDay, WeatherDisplay, WeatherHour, WeatherState},
};
use crate::published::Published;

/// 2025-12-22.
const NOW_MS: i64 = 1_766_400_000_000;

fn error() -> Option<String> {
    Some("Example \"é\" 🦀\n\t\\ \u{1} </x>".into())
}

pub fn place() -> Place {
    Place {
        name: "Porto".into(),
        country: "Portugal".into(),
        region: "Norte".into(),
        timezone: "Europe/Lisbon".into(),
        latitude: 41.15,
        longitude: -8.61,
    }
}

fn clock() -> WorldClockState {
    WorldClockState {
        clock_display: Some(ClockDisplay {
            time: "10:40".into(),
            date: "Monday 22 December".into(),
            offset: "UTC+0".into(),
        }),
        timezone: "Europe/Lisbon".into(),
        label: "Porto".into(),
        city: "Lisbon".into(),
        abbreviation: "WET".into(),
        utc_offset_seconds: 3_600,
        timezone_region_ids: vec!["PT".into()],
    }
}

fn lunar() -> LunarPhase {
    LunarPhase {
        phase: LunarPhaseName::WaxingCrescent,
        fraction: 0.08,
        illumination_percent: 6,
        age_days: 2.4,
        evaluated_unix_ms: NOW_MS + 1,
        approximate: true,
        method: "mean-synodic-month".into(),
        time_basis: "utc".into(),
    }
}

fn subsolar() -> SubsolarPoint {
    SubsolarPoint {
        latitude: -23.43,
        longitude: 19.6,
        evaluated_unix_ms: NOW_MS + 2,
        approximate: true,
        method: "solar-equation".into(),
    }
}

fn weather() -> WeatherState {
    WeatherState {
        display: Some(WeatherDisplay {
            temperature: "12°".into(),
            apparent_temperature: "10°".into(),
            low: "7°".into(),
            high: "14°".into(),
            precipitation: "35%".into(),
            wind: "18 km/h".into(),
            updated: "10:30".into(),
            palette: "wet".into(),
            hour_indices: Some(vec![0, 1]),
            time: "10:40".into(),
            sunrise: "07:55".into(),
            sunset: "17:09".into(),
            solar_noon: "12:32".into(),
            daylight: "9 h 14 min".into(),
            sun_available: Some(true),
            sun_estimated: Some(false),
            sun_altitude: "20°".into(),
            sun_altitude_degrees: Some(20.25),
            sun_peak_altitude: "25°".into(),
            sky_available: Some(true),
            sky_phase: "day".into(),
            sky_approximate: Some(false),
            sky_progress: Some(0.3),
            sky_start: "07:55".into(),
            sky_mid: "12:32".into(),
            sky_end: "17:09".into(),
            sky_remaining: "6 h 29 min".into(),
            sky_length: "9 h 14 min".into(),
            sky_start_clock_fraction: Some(0.33),
            sky_end_clock_fraction: Some(0.715),
            now_clock_fraction: Some(0.444),
        }),
        available: true,
        id: "city:porto".into(),
        location: "Porto".into(),
        home: true,
        timezone: "Europe/Lisbon".into(),
        utc_offset_seconds: 3_600,
        timezone_region_ids: vec!["PT".into()],
        latitude: 41.15,
        longitude: -8.61,
        condition: "Light rain".into(),
        condition_code: 61,
        is_day: true,
        temperature_c: 12.25,
        apparent_temperature_c: 10.5,
        high_c: 14.0,
        low_c: 7.1,
        precipitation_probability: 35,
        precipitation_mm: 0.4,
        wind_speed_kmh: 18.5,
        wind_direction_degrees: 270,
        wind_gust_kmh: 31.5,
        humidity_percent: 82,
        sunrise_unix_ms: NOW_MS - 9_900_000,
        sunset_unix_ms: NOW_MS + 23_340_000,
        updated_unix_ms: NOW_MS - 600_000,
        solar_noon: Some(SolarNoon {
            unix_ms: NOW_MS + 6_720_000,
            evaluated_unix_ms: NOW_MS + 3,
            local_date: "2025-12-22".into(),
            timezone: "Europe/Lisbon".into(),
            utc_offset_seconds: 3_600,
            approximate: true,
            method: "solar-equation".into(),
        }),
        hourly: vec![WeatherHour {
            display: Some(HourDisplay {
                temperature: "13°".into(),
                precipitation: "40%".into(),
                time: "11".into(),
                temperature_fraction: 0.5,
            }),
            time_unix_ms: NOW_MS + 1_200_000,
            temperature_c: 13.0,
            precipitation_probability: 40,
            precipitation_mm: 0.6,
            wind_speed_kmh: 19.5,
            wind_direction_degrees: 265,
            condition: "Rain".into(),
            condition_code: 63,
            is_day: true,
        }],
        daily: vec![WeatherDay {
            display: Some(DayDisplay {
                low: "7°".into(),
                high: "14°".into(),
                precipitation: "45%".into(),
                day: "Mon".into(),
                low_fraction: 0.1,
                span_fraction: 0.8,
            }),
            date_unix_ms: NOW_MS - 38_400_000,
            high_c: 14.0,
            low_c: 7.1,
            precipitation_probability: 45,
            condition: "Rain".into(),
            condition_code: 63,
            sunrise_unix_ms: NOW_MS - 9_900_000,
            sunset_unix_ms: NOW_MS + 23_340_000,
        }],
        error: error(),
    }
}

pub fn activity() -> ActivityState {
    ActivityState {
        available: true,
        syncing: true,
        event_count: 3,
        incomplete_todo_count: 5,
        agenda: Some(agenda::CatalogInfo {
            catalog_revision: 4,
            import_revision: 2,
            today: "2025-12-22".into(),
            timezone: "Europe/Lisbon".into(),
        }),
        next_event: Some(ActivityEvent {
            id: "event-1".into(),
            source_id: "calendar".into(),
            calendar_name: "Work".into(),
            color: "#6750a4".into(),
            title: "Design review".into(),
            start_unix_ms: NOW_MS + 3_600_000,
            end_unix_ms: NOW_MS + 5_400_000,
            all_day: true,
            start_date: Some("2025-12-22".into()),
            end_date: Some("2025-12-23".into()),
            timezone: Some("Europe/Lisbon".into()),
            location: "Room 1".into(),
            url: "https://calendar.example/1".into(),
        }),
        sources: vec![ActivitySourceState {
            id: "calendar".into(),
            name: "Work".into(),
            kind: "ics".into(),
            available: true,
            item_count: 9,
            error: error(),
        }],
        world_clocks: vec![clock()],
        locations: vec![Location {
            subtitle: "Norte, Portugal".into(),
            id: "city:porto".into(),
            clock: clock(),
            clock_unavailable: true,
            latitude: 41.15,
            longitude: -8.61,
            has_coordinates: true,
            home: true,
            current: true,
            removable: true,
            place: Some(place()),
            location_mode: Some("automatic".into()),
            location_source: Some(LocationSource::NonIp),
            accuracy_meters: Some(26_000.0),
            verified_unix_ms: Some(NOW_MS - 700_000),
            location_detail: Some("Found 11 minutes ago".into()),
            has_weather: true,
            weather: Some(weather()),
            lunar: Some(lunar()),
            subsolar: Some(subsolar()),
        }],
        location_catalog: Some(CatalogInfo {
            revision: 3,
            writable: true,
            status: Some("Saved".into()),
        }),
        lunar: Some(lunar()),
        subsolar: Some(subsolar()),
        weather: weather(),
        weather_locations: vec![weather()],
        error: error(),
    }
}

pub fn timezone() -> TimezoneState {
    TimezoneState {
        available: true,
        timezone: "Europe/Lisbon".into(),
        city: "Lisbon".into(),
        abbreviation: "WET".into(),
        utc_offset_seconds: 3_600,
        timezone_region_ids: vec!["PT".into()],
        accepted_location: Some(AcceptedLocation {
            timezone: "Europe/Lisbon".into(),
            latitude: 41.2,
            longitude: -8.7,
            verified_at: 1_766_399_300.5,
            source: LocationSource::Ip,
            accuracy_meters: Some(25_000.0),
        }),
        location_control: Some(location_control()),
        location_status: Some("Found".into()),
        location_error: Some("Location service unavailable".into()),
        error: error(),
    }
}

pub fn location_control() -> LocationControl {
    LocationControl {
        available: true,
        revision: 7,
        manual: true,
        paused: true,
        uncertain: true,
        effective_place: Some(place()),
        operation_id: Some("example-operation".into()),
        operation_status: Some("committed".into()),
    }
}

pub fn snapshot() -> ActivitySnapshot {
    ActivitySnapshot {
        activity: Published::example(activity()),
        timezone: Published::example(timezone()),
    }
}

pub fn range() -> ActivityRange {
    ActivityRange {
        from_unix_ms: NOW_MS,
        to_unix_ms: NOW_MS + 86_400_000,
        events: activity().next_event.into_iter().collect(),
        todos: vec![todo()],
        busy_dates: vec!["2025-12-22".into()],
        days: [(
            "2025-12-22".into(),
            ActivityDay {
                event_ids: vec!["event-1".into()],
                todo_ids: vec!["task-1".into()],
            },
        )]
        .into(),
        left_out: 0,
        local_date: "2025-12-22".into(),
    }
}

pub fn todo() -> TodoItem {
    TodoItem {
        id: "task-1".into(),
        source_id: "local".into(),
        title: "Write release".into(),
        completed: true,
        priority: 7,
        due_unix_ms: Some(NOW_MS + 7_200_000),
        due_date: Some("2025-12-22".into()),
        created_unix_ms: NOW_MS - 4,
        completed_unix_ms: Some(NOW_MS + 4),
    }
}

pub fn record() -> agenda::Record {
    agenda::Record {
        id: "item-1".into(),
        kind: ItemKind::Task,
        source_id: "local".into(),
        source_uid: Some("uid-1".into()),
        revision: 6,
        title: "Write release".into(),
        notes: "Example".into(),
        links: vec![agenda::Link {
            id: "link".into(),
            label: "Notes".into(),
            url: "https://notes.example/1".into(),
        }],
        schedule: agenda::Schedule {
            mode: agenda::ScheduleMode::Timed,
            start_date: Some("2026-01-15".into()),
            end_date: Some("2026-01-16".into()),
            start_unix_ms: Some(1_768_464_000_000),
            end_unix_ms: Some(1_768_467_600_000),
            timezone: Some("Europe/Lisbon".into()),
        },
        created_unix_ms: NOW_MS - 5,
        modified_unix_ms: NOW_MS - 3,
        capabilities: capabilities(),
        event: Some(agenda::EventDetails {
            location: "Room 1".into(),
            people: vec!["Alex".into()],
            status: "confirmed".into(),
        }),
        task: Some(agenda::TaskDetails {
            priority: 7,
            status: "open".into(),
            completed: true,
            completed_unix_ms: Some(NOW_MS + 4),
            checklist: vec![agenda::ChecklistStep {
                id: "step".into(),
                text: "Run tests".into(),
                checked: true,
            }],
        }),
    }
}

fn capabilities() -> agenda::Capabilities {
    agenda::Capabilities {
        write: true,
        delete: false,
        complete: true,
    }
}

fn source_diagnostics() -> agenda::SourceDiagnostics {
    agenda::SourceDiagnostics {
        failing_source_count: 1,
        source_error: error(),
    }
}

pub fn list() -> agenda::ListResult {
    let record = record();
    agenda::ListResult {
        diagnostics: source_diagnostics(),
        items: vec![agenda::Summary {
            id: record.id,
            kind: record.kind,
            source_id: record.source_id,
            source_uid: record.source_uid,
            revision: record.revision,
            title: record.title,
            schedule: record.schedule,
            created_unix_ms: record.created_unix_ms,
            modified_unix_ms: record.modified_unix_ms,
            capabilities: record.capabilities,
            event: Some(agenda::EventSummary {
                status: "confirmed".into(),
                location: "Room 1".into(),
            }),
            task: Some(agenda::TaskSummary {
                priority: 7,
                status: "open".into(),
                completed: true,
                completed_unix_ms: Some(NOW_MS + 4),
            }),
        }],
        next_cursor: Some(Cursor {
            list: [7; 32],
            after: 100,
        }),
        catalog_revision: 4,
        today: "2025-12-22".into(),
        timezone: "Europe/Lisbon".into(),
    }
}

pub fn mutation() -> agenda::MutationResult {
    agenda::MutationResult {
        item: Some(record()),
        catalog_revision: 5,
        request_id: "request-1".into(),
        deleted_id: None,
    }
}

pub fn markers() -> agenda::MarkersResult {
    agenda::MarkersResult {
        diagnostics: source_diagnostics(),
        days: vec![agenda::Marker {
            date: "2026-01-15".into(),
            event: false,
            task: true,
        }],
        catalog_revision: 4,
        today: "2025-12-22".into(),
        timezone: "Europe/Lisbon".into(),
    }
}
