//! Made-up values with every optional part present and hardly two numbers alike.
use super::{
    PowerSnapshot,
    battery::{
        BatteryDeviceState, BatteryDisplay, BatteryHistoryPoint, BatteryHistoryState,
        BatteryOperationState, BatteryPolicyState, BatteryProfileAction, BatteryProtectionState,
        BatteryState, Break, Changed, ChargeForecast, Chart, DeviceDisplay, EnergyBin,
        EnergyHistory, HistoryView, NotChanged, Point, Series, ThresholdOutcome, Window,
    },
    operations::Operation,
    profile::{
        BatteryAutomationState, PowerProfile, PowerProfileAction, PowerProfileHold,
        PowerProfileState,
    },
    sleep::{
        Accepted, Action, CriticalPolicy, CriticalState, LidAction, LidState, PowerSleepState,
        SleepDiagnostics, SleepInhibitor, SleepOperation, SleepPolicy, SleepPolicyState,
        SleepProfile,
    },
};
use crate::published::Published;
use shelllist_daemon_core::socket::Refused;

fn error() -> Option<String> {
    Some("Example \"é\" 🦀\n\t\\ \u{1} </x>".into())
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
        window: Window::Day,
        chart: Chart {
            percentage: series(71.0),
            power: series(21.5),
        },
    }
}

pub fn changed() -> Changed {
    Changed {
        battery: battery(),
        operation: Some(ThresholdOutcome {
            battery_id: "BAT0".into(),
            start_percent: 75,
            end_percent: 80,
            verified: true,
        }),
    }
}

/// One that is over, and the daemon would not do it.
pub fn operation() -> Operation {
    Operation {
        id: "battery-operation-1".into(),
        cancellation_requested: true,
        outcome: Some(Err(Refused::Said(NotChanged::NotPlugged))),
    }
}

pub fn accepted(action: Action) -> Accepted {
    Accepted {
        power_sleep: power_sleep(),
        operation: Some(action),
    }
}

pub fn snapshot() -> PowerSnapshot {
    PowerSnapshot {
        battery: Published::example(battery()),
        power_profile: Published::example(power_profile()),
        power_sleep: Published::example(power_sleep()),
        sleep_policy: Published::example(sleep_policy()),
    }
}
