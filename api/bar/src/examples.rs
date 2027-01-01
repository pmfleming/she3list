//! Made-up values with every optional part present and hardly two numbers alike.
//!
//! Every field is written out, without `..Default::default()`: a state that gets a field
//! has to get it here too, and so goes through the tests of this crate and of the daemons.
use serde_json::json;

use crate::{
    Publication, Published, Snapshot,
    activity::{
        ActivitySourceState, ActivityState,
        agenda::{self, ItemKind},
        calendar::{ActivityDay, ActivityEvent, ActivityRange, TodoItem},
        location::{
            AcceptedLocation, CatalogInfo, ClockDisplay, Location, LocationControl, LocationSource,
            Place, TimezoneState, WorldClockState,
        },
        sky::{LunarPhase, LunarPhaseName, SolarNoon, SubsolarPoint},
        weather::{DayDisplay, HourDisplay, WeatherDay, WeatherDisplay, WeatherHour, WeatherState},
    },
    displays::{
        DisplayPolicy, DisplayPolicyState, DockingState, focus,
        layout::{Advanced, Alignment, Document, Identity, Layout, Relative, Setting, Side, Trial},
        output::{Hardware, Mode, Observed, Options, Output},
        profiles,
    },
    notifications::{
        active::{
            ActiveNotification, ContextAction, NotificationAction, NotificationActiveState,
            NotificationHints, ToastDeck,
        },
        center::{
            AppSummary, CenterPage, DateBucket, Preview, PreviewHints, Timeline, TimelineEntry,
        },
        history::{CatalogRecord, HistoryNotification, HistoryPage, Position},
        settings::{AppPolicy, NotificationState, Settings, Sharing},
    },
    power::{
        battery::{
            BatteryDeviceState, BatteryDisplay, BatteryHistoryPoint, BatteryHistoryState,
            BatteryOperationState, BatteryPolicyState, BatteryProfileAction,
            BatteryProtectionState, BatteryState, Break, ChargeForecast, Chart, DeviceDisplay,
            EnergyBin, EnergyHistory, HistoryView, Point, Series,
        },
        profile::{
            BatteryAutomationState, PowerProfile, PowerProfileAction, PowerProfileHold,
            PowerProfileState,
        },
        sleep::{
            CriticalPolicy, CriticalState, LidAction, LidState, PowerSleepState, SleepDiagnostics,
            SleepInhibitor, SleepOperation, SleepPolicy, SleepPolicyState, SleepProfile,
        },
    },
    status::{
        audio::AudioState,
        brightness::BrightnessState,
        media::{
            MediaContentType, MediaContentTypeSource, MediaControlMode, MediaPlayer, MediaSource,
            MediaSourceService, MediaState,
        },
        osd_hardware::OsdHardwareState,
        theme::ThemeRoles,
    },
};

/// Text that a writer of lines or of markup could spoil.
pub const ERROR: &str = "Example \"é\" 🦀\n\t\\ \u{1} </x>";
/// 2025-12-22.
pub const NOW_MS: i64 = 1_766_400_000_000;

fn error() -> Option<String> {
    Some(ERROR.into())
}

fn place() -> Place {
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

pub fn audio() -> AudioState {
    AudioState {
        available: true,
        sink_name: "alsa_output.example".into(),
        sink_description: "Speakers".into(),
        volume_percent: 55,
        muted: true,
        input_available: true,
        source_name: "alsa_input.example".into(),
        source_description: "Microphone".into(),
        input_muted: true,
        error: error(),
    }
}

pub fn brightness() -> BrightnessState {
    BrightnessState {
        available: true,
        device: "example_backlight".into(),
        brightness: 9_007_199_254_740_991,
        max_brightness: 9_007_199_254_740_993,
        percent: 62,
        error: error(),
    }
}

fn point() -> BatteryHistoryPoint {
    BatteryHistoryPoint {
        timestamp_ms: 1_766_399_880_000,
        active_time_ms: 120_000,
        continuous: true,
        mode: "charging".into(),
        percentage: 71,
        power_watts: 21.5,
        power_valid: Some(true),
        time_to_full_seconds: Some(1_800),
        charging: true,
        plugged: true,
    }
}

fn protection() -> BatteryProtectionState {
    BatteryProtectionState {
        supported: true,
        backend: "example-sysfs".into(),
        managed: true,
        enabled: true,
        start_percent: Some(75),
        end_percent: Some(80),
        desired_start_percent: Some(74),
        desired_end_percent: Some(81),
        desired_enabled: true,
        thresholds_verified: true,
        charge_once_active: true,
        supports_start: true,
        supports_end: true,
        supports_charge_behaviour: true,
        charge_behaviour: Some("auto".into()),
        available_behaviours: vec!["auto".into(), "inhibit-charge".into()],
        error: error(),
    }
}

pub fn battery() -> BatteryState {
    BatteryState {
        display: Some(BatteryDisplay {
            percentage: "72%".into(),
            power: "21.6 W".into(),
            estimate: Some("30 min to 80%".into()),
            health: "92%".into(),
            cycles: "143".into(),
        }),
        available: true,
        native_path: "BAT0".into(),
        percentage: 72,
        state: "charging".into(),
        charging: true,
        plugged: true,
        power_watts: 21.6,
        power_available: true,
        time_to_empty_seconds: 7_201,
        time_to_full_seconds: 1_801,
        health_percent: Some(92),
        cycles: Some(143),
        warning: true,
        critical: true,
        policy: BatteryPolicyState {
            warning_percent: 21,
            critical_percent: 9,
            notify_warning: true,
            notify_critical: true,
            warning_profile: BatteryProfileAction::KeepCurrent,
            critical_profile: BatteryProfileAction::Balanced,
            recovery_margin_percent: 3,
            notify_when_full: true,
            auto_power_saver: true,
        },
        operation: BatteryOperationState {
            kind: "calibration".into(),
            battery_id: "BAT0".into(),
            phase: "charging".into(),
            started_unix_ms: 1_766_390_000_000,
            expires_unix_ms: 1_766_480_000_000,
        },
        protection: protection(),
        devices: vec![BatteryDeviceState {
            display: Some(DeviceDisplay {
                energy_now: "41.2 Wh".into(),
                energy_full: "57.1 Wh".into(),
                energy_design: "62 Wh".into(),
                desired_range: "74–81%".into(),
            }),
            id: "BAT0".into(),
            vendor: "Example Cells".into(),
            model: "EX-100".into(),
            serial: "EXAMPLE-0001".into(),
            present: true,
            percentage: 73,
            state: "charging".into(),
            power_watts: 21.7,
            energy_now_wh: Some(41.2),
            energy_full_wh: Some(57.1),
            energy_full_design_wh: Some(62.0),
            voltage_volts: Some(12.3),
            health_percent: Some(93),
            cycles: Some(144),
            protection: protection(),
        }],
        history: BatteryHistoryState {
            retention_days: 7,
            last_charge_timestamp_ms: 1_766_300_000_000,
            latest_timestamp_ms: 1_766_399_940_000,
            active_duration_ms: 240_000,
            points: vec![point()],
            current_point: Some(point()),
            energy: EnergyHistory {
                bars: vec![EnergyBin {
                    x0: 0.125,
                    x1: 0.25,
                    value: 0.7,
                    observed_ms: 110_000,
                }],
                maximum: 0.75,
                total_wh: 1.4,
                interval_ms: 900_000,
                active_duration_ms: 241_000,
                observed_ms: 230_000,
            },
        },
        forecast: ChargeForecast {
            duration_label: "30 min".into(),
            limit: Some(80),
            target: 82,
            percentage: 76,
            seconds: 1_802.5,
            estimating: true,
            status: "charging".into(),
            approximate: true,
            scope: "limit".into(),
        },
        error: error(),
    }
}

pub fn power_profile() -> PowerProfileState {
    PowerProfileState {
        available: true,
        profile: "balanced".into(),
        driver: "multiple".into(),
        profiles: vec![PowerProfile {
            name: "performance".into(),
            driver: "multiple".into(),
            platform_driver: "platform_profile".into(),
        }],
        next_manual_profile: Some("performance".into()),
        performance_degraded: "high-operating-temperature".into(),
        version: "0.30".into(),
        battery_aware: Some(true),
        actions: vec![PowerProfileAction {
            name: "amdgpu_panel_power".into(),
            description: "Panel power savings".into(),
            enabled: true,
        }],
        active_holds: vec![PowerProfileHold {
            application_id: "com.example.Game".into(),
            profile: "performance".into(),
            reason: "Playing".into(),
        }],
        battery_automation: BatteryAutomationState {
            level: "warning".into(),
            status: "applied".into(),
            profile: "power-saver".into(),
            error: error(),
        },
        error: error(),
    }
}

pub fn power_sleep() -> PowerSleepState {
    PowerSleepState {
        available: true,
        can_suspend: "yes".into(),
        can_hibernate: "challenge".into(),
        preparing_for_sleep: true,
        resume_generation: 11,
        operation: SleepOperation {
            id: 12,
            action: "suspend".into(),
            phase: "accepted".into(),
            job: Some("/org/freedesktop/systemd1/job/7".into()),
            error: error(),
        },
        lock_before_sleep: true,
        keep_awake: true,
        inhibitors: vec![SleepInhibitor {
            what: "sleep:idle".into(),
            who: "Example".into(),
            why: "Writing a disc".into(),
            mode: "block".into(),
            uid: 1_001,
            pid: 4_242,
        }],
        diagnostics: SleepDiagnostics {
            hardware: Some("Example laptop".into()),
            suspend_mode: Some("s2idle".into()),
            supported_suspend_modes: vec!["s2idle".into(), "deep".into()],
            disk_swap_available: Some(true),
            resume_device_configured: Some(false),
            hibernate_issues: vec!["No resume device".into()],
            guidance: vec!["Set a resume device".into()],
        },
        error: error(),
    }
}

pub fn sleep_policy() -> SleepPolicyState {
    SleepPolicyState {
        available: true,
        policy: SleepPolicy {
            lid_action: LidAction::Hibernate,
            critical_battery: CriticalPolicy {
                enabled: true,
                percent: 5,
                grace_seconds: 61,
            },
            same_profile: true,
            battery: SleepProfile {
                sleep_minutes: 30,
                hibernate_minutes: 120,
            },
            plugged: SleepProfile {
                sleep_minutes: 60,
                hibernate_minutes: 180,
            },
        },
        active_profile: "battery".into(),
        hibernate_available: true,
        hibernate_ready: true,
        hibernate_error: error(),
        lid: LidState {
            closed: Some(false),
            available: true,
            managed: true,
            error: error(),
        },
        critical_battery: CriticalState {
            phase: "countdown".into(),
            remaining_seconds: 42,
            error: error(),
        },
        last_error: Some("Suspend failed".into()),
        error: error(),
    }
}

pub fn media() -> MediaState {
    let player = MediaPlayer {
        id: "org.mpris.MediaPlayer2.example".into(),
        // Never sent: a name of a connection on the bus.
        owner: String::new(),
        metadata_sources: [("title".into(), "web".into())].into(),
        identity: "Example player".into(),
        desktop_entry: "com.example.Player".into(),
        content_type: MediaContentType::Podcast,
        content_type_source: MediaContentTypeSource::Url,
        source: Some(MediaSource {
            url: "https://media.example/episode".into(),
            service: Some(MediaSourceService::Pocketcasts),
        }),
        control_mode: MediaControlMode::Seek,
        playback_status: "Playing".into(),
        title: "Episode 1".into(),
        artist: "Example".into(),
        album: "Season 2".into(),
        art_url: "https://media.example/art.png".into(),
        length_us: 1_800_000_001,
        position_us: 60_000_002,
        position_observed_at_unix_ms: 1_766_400_000_003,
        playback_rate: 1.25,
        can_raise: true,
        can_control: true,
        can_play: true,
        can_pause: true,
        can_seek: true,
        can_next: true,
        can_previous: true,
    };
    MediaState {
        available: true,
        active_player: Some(player.id.clone()),
        pinned_player: Some(player.id.clone()),
        players: vec![player],
        error: error(),
    }
}

pub fn osd_hardware() -> OsdHardwareState {
    OsdHardwareState {
        available: true,
        caps_lock: true,
        num_lock: true,
        keyboard_backlight_percent: Some(33),
        microphone_privacy: true,
        camera_privacy: true,
        error: error(),
    }
}

pub fn notification() -> ActiveNotification {
    ActiveNotification {
        id: 42,
        identity_icon: "/icons/example.svg".into(),
        context_actions: vec![ContextAction {
            key: "copy-code".into(),
            label: "Copy 123456".into(),
            icon: "content_copy".into(),
        }],
        interaction_blocked: true,
        app_name: "Example Chat".into(),
        app_icon: "example-chat".into(),
        summary: "Alex".into(),
        body: "Your code is 123456".into(),
        actions: vec![NotificationAction {
            key: "default".into(),
            label: "Open".into(),
        }],
        hints: NotificationHints {
            urgency: 2,
            category: "im.received".into(),
            desktop_entry: "com.example.Chat".into(),
            image_path: "/images/alex.png".into(),
            sound_name: "message-new-instant".into(),
            sound_file: "/sounds/message.oga".into(),
            resident: true,
            transient: true,
            suppress_sound: true,
            image_data_present: true,
        },
        created_unix_ms: 1_766_399_000_001,
        updated_unix_ms: 1_766_399_000_002,
        expires_unix_ms: Some(1_766_399_000_003),
        toast_visible: true,
        dnd_bypass: true,
        toast_expires_unix_ms: Some(1_766_399_000_004),
        group_key: "com.example.Chat:alex".into(),
        source_monitor: "DP-1".into(),
        snoozed_until_unix_ms: Some(1_766_399_000_005),
    }
}

pub fn notification_active() -> NotificationActiveState {
    NotificationActiveState {
        available: true,
        revision: 17,
        notifications: vec![notification()],
        toast_decks: vec![ToastDeck {
            monitor: "DP-1".into(),
            key: "com.example.Chat:alex".into(),
            records: vec![notification()],
        }],
        error: error(),
    }
}

pub fn notifications() -> NotificationState {
    NotificationState {
        available: true,
        count: 4,
        dnd: true,
        dnd_until_unix_ms: Some(1_766_410_000_000),
        inhibited: true,
        text: "4".into(),
        tooltip: "4 notifications".into(),
        alt: "dnd-notification".into(),
        class_name: "dnd-notification".into(),
        backend: "native".into(),
        history_revision: 18,
        settings: Some(Settings {
            countdown: true,
            code_expiry_seconds: 120,
            history_days: 30,
        }),
        sharing: Some(Sharing {
            available: true,
            active: true,
            prompt: true,
            generation: 3,
            until_unix_ms: Some(1_766_405_000_000),
            until_sharing_ends: true,
        }),
        app_policies: [(
            "com.example.Chat".into(),
            AppPolicy {
                silent: true,
                until_unix_ms: Some(1_766_406_000_000),
                group_similar: true,
                bypass_dnd: true,
            },
        )]
        .into(),
        error: error(),
    }
}

fn setting() -> Setting {
    Setting {
        name: "DP-1".into(),
        mode: "3840x2160@120.00Hz".into(),
        x: 1536,
        y: -40,
        scale: 1.5,
        transform: 1,
        enabled: true,
        mirror_of: "HDMI-A-1".into(),
        identity: Some(Identity {
            make: "Example".into(),
            model: "Desk 27".into(),
            serial: "DESK-1".into(),
            description: "Example Desk 27".into(),
        }),
        relative: Some(Relative {
            reference: "eDP-1".into(),
            side: Side::Right,
            alignment: Alignment::Center,
            gap: 8,
        }),
        match_connector: true,
        advanced: advanced(),
    }
}

fn advanced() -> Advanced {
    Advanced {
        vrr: Some(true),
        bit_depth: Some(10),
        color: Some("hdr".into()),
        sdr_brightness: Some(1.2),
        sdr_saturation: Some(0.9),
    }
}

fn layout() -> Layout {
    Layout {
        outputs: vec![setting()],
    }
}

pub fn display_policy() -> DisplayPolicyState {
    DisplayPolicyState {
        available: true,
        baseline: "baseline-desk".into(),
        policy: DisplayPolicy {
            prefer_external: true,
        },
        status: "layout-preview".into(),
        docking_state: DockingState::Failed,
        error: error(),
        outputs: vec![Output {
            observed: Observed {
                id: 1,
                name: "DP-1".into(),
                description: "Example Desk 27".into(),
                make: "Example".into(),
                model: "Desk 27".into(),
                serial: "DESK-1".into(),
                width: 3840,
                height: 2160,
                disabled: true,
                focused: true,
                scale: 1.5,
                refresh_rate: 119.88,
                x: 1537,
                y: -41,
                transform: 3,
                available_modes: vec!["3840x2160@119.88Hz".into()],
                mirror_of: "2".into(),
                vrr: Some(true),
                current_format: Some("XRGB2101010".into()),
                color_management_preset: Some("hdr".into()),
                sdr_brightness: Some(1.1),
                sdr_saturation: Some(0.8),
                hardware_details: Hardware {
                    hdr: Some(true),
                    bt2020: Some(false),
                    chroma: Some(true),
                    vrr_capable: Some(true),
                },
            },
            supported: true,
            internal: true,
            current_mode: "3840x2160@119.88Hz".into(),
            modes: vec![Mode {
                id: "3840x2160@119.88Hz".into(),
                width: 3840,
                height: 2160,
                rate: 119.88,
                size: "3840 × 2160".into(),
            }],
            mirror_of: "HDMI-A-1".into(),
            advanced_observed: advanced(),
            advanced_options: Options {
                vrr: vec![false, true],
                bit_depth: vec![8, 10],
                color: vec!["srgb".into(), "hdr".into()],
                sdr_brightness: true,
                sdr_saturation: true,
            },
        }],
        layout: Document {
            profiles: profiles::Catalog {
                items: vec![profiles::Profile {
                    name: "Desk".into(),
                    layout: layout(),
                    required: vec!["DP-1".into()],
                    priority: -10,
                    plugged: Some(true),
                    lid_closed: Some(false),
                }],
                automatic: true,
                active: Some("Desk".into()),
                fallback: Some("Travel".into()),
                revision: 4,
                attempted: Some("Office".into()),
                error: error(),
            },
            manual_enablement: true,
            saved: layout(),
            trial: Some(Trial {
                profile: Some("Desk".into()),
                automatic: true,
                id: "trial-desk".into(),
                expires_at: 2_147_483_647,
                proposed: layout(),
                previous: layout(),
            }),
        },
        focus: focus::State {
            available: true,
            values: [
                ("cursor:no_warps".into(), json!(true)),
                ("input:follow_mouse".into(), json!(2)),
            ]
            .into(),
            saved: [("cursor:no_warps".into(), json!(false))].into(),
            error: error(),
        },
        configured_outputs: vec![setting()],
        profile_context: profiles::Context {
            plugged: Some(true),
            lid_closed: Some(false),
        },
        profile_reason: "Matched: Desk (priority -10, 1 required displays)".into(),
        profile_bindings: [("DP-1".into(), "DP-2".into())].into(),
    }
}

/// The state of every stream that has a type.
pub fn snapshot() -> Snapshot {
    fn published<T>(revision: u64, state: T) -> Option<Published<T>> {
        let publication = Publication {
            epoch: "example-epoch".into(),
            revision,
            previous_epoch: Some("example-epoch-before".into()),
        };
        Some(Published { publication, state })
    }
    Snapshot {
        activity: published(1, activity()),
        audio: published(2, audio()),
        battery: published(3, battery()),
        brightness: published(4, brightness()),
        display_policy: published(5, display_policy()),
        media: published(6, media()),
        notification_active: published(7, notification_active()),
        notifications: published(8, notifications()),
        osd_hardware: published(9, osd_hardware()),
        power_profile: published(10, power_profile()),
        power_sleep: published(11, power_sleep()),
        sleep_policy: published(12, sleep_policy()),
        theme: published(13, ThemeRoles::default()),
        timezone: published(crate::publication::MAX_REVISION, timezone()),
        others: Default::default(),
    }
}

pub fn battery_history() -> HistoryView {
    let point = |value| Point {
        x: 0.25,
        value,
        timestamp_ms: 1_766_399_880_000,
        charging: true,
        label: "10:38".into(),
    };
    let series = |value| Series {
        segments: vec![vec![point(value)], vec![point(value + 1.0)]],
        breaks: vec![Break {
            from: point(value),
            to: point(value + 1.0),
        }],
        maximum: 100.0,
        axis_maximum: 101.0,
        tick_labels: vec!["0".into(), "50".into()],
        active_duration_ms: 240_000,
        duration_label: "4 min".into(),
        has_active_timeline: true,
    };
    HistoryView {
        history: battery().history,
        hours: 24,
        chart: Chart {
            percentage: series(71.0),
            power: series(21.5),
        },
    }
}

pub fn activity_range() -> ActivityRange {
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

pub fn agenda_record() -> agenda::Record {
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

pub fn agenda_list() -> agenda::ListResult {
    let record = agenda_record();
    agenda::ListResult {
        diagnostics: source_diagnostics(),
        items: vec![agenda::Summary {
            summary: true,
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
        next_cursor: Some("cursor".into()),
        catalog_revision: 4,
        today: "2025-12-22".into(),
        timezone: "Europe/Lisbon".into(),
    }
}

pub fn agenda_mutation() -> agenda::MutationResult {
    agenda::MutationResult {
        item: Some(agenda_record()),
        catalog_revision: 5,
        request_id: "request-1".into(),
        deleted_id: None,
    }
}

pub fn agenda_markers() -> agenda::MarkersResult {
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

pub fn position() -> Position {
    Position {
        created: 1_766_399_000_001,
        id: 42,
    }
}

pub fn notification_entry() -> HistoryNotification {
    HistoryNotification {
        history_id: 77,
        notification: notification(),
        closed_unix_ms: Some(1_766_399_500_000),
        close_reason: Some(2),
    }
}

fn catalog_record() -> CatalogRecord {
    CatalogRecord {
        history_id: Some(77),
        notification: notification(),
        closed_unix_ms: Some(1_766_399_500_000),
        close_reason: Some(2),
    }
}

pub fn history_page() -> HistoryPage {
    HistoryPage {
        epoch: "example-epoch".into(),
        revision: "18".into(),
        query: "code".into(),
        records: vec![catalog_record()],
        next_cursor: Some("cursor".into()),
        scope_limit: 5_000,
        anchor_reached: true,
    }
}

fn preview() -> Preview {
    Preview {
        id: 42,
        created_unix_ms: 1_766_399_000_001,
        app_key: "com.example.Chat".into(),
        app_name: "Example Chat".into(),
        app_icon: "example-chat".into(),
        identity_icon: "/icons/example.svg".into(),
        hints: PreviewHints {
            desktop_entry: "com.example.Chat".into(),
            image_path: "/images/alex.png".into(),
        },
        summary: "Alex".into(),
        body: "Your code is 123456".into(),
        closed_unix_ms: Some(1_766_399_500_000),
        snoozed_until_unix_ms: Some(1_766_399_000_005),
    }
}

/// One of each view.
pub fn center_pages() -> [CenterPage; 3] {
    let (epoch, revision, query) = ("example-epoch", "18", "code");
    [
        CenterPage::Timeline(Timeline {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            app_key: "com.example.Chat".into(),
            dates: vec![DateBucket {
                key: "2025-12-22".into(),
                count: 3,
            }],
            period_day: "2025-12-22".into(),
            recent: Some(vec![preview()]),
            date: "2025-12-22".into(),
            count: 3,
            total_rows: 4,
            offset: 5,
            next_offset: Some(6),
            anchor_reached: true,
            entries: vec![TimelineEntry {
                key: "example".into(),
                preview: preview(),
                members: vec![position()],
            }],
        }),
        CenterPage::Apps {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            apps: vec![AppSummary {
                key: "com.example.Chat".into(),
                count: 3,
                total_count: 7,
                latest: preview(),
            }],
            total_apps: 8,
            offset: 9,
            next_offset: Some(10),
            anchor_reached: true,
        },
        CenterPage::App {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            app_key: "com.example.Chat".into(),
            count: 11,
            total_count: 12,
            page: 2,
            pages: 3,
            overview: vec![preview()],
            entries: vec![preview()],
            selected: Some(Box::new(catalog_record())),
        },
    ]
}
