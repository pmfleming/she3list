//! The battery: its state, its history, and what can be set.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{READ, examples, slow_effect};
use crate::published::Published;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryState {
    pub display: Option<BatteryDisplay>,
    pub available: bool,
    pub native_path: String,
    pub percentage: u8,
    pub state: String,
    pub charging: bool,
    pub plugged: bool,
    pub power_watts: f64,
    pub power_available: bool,
    pub time_to_empty_seconds: u64,
    pub time_to_full_seconds: u64,
    pub health_percent: Option<u8>,
    pub cycles: Option<u32>,
    pub warning: bool,
    pub critical: bool,
    pub policy: BatteryPolicyState,
    pub operation: BatteryOperationState,
    pub protection: BatteryProtectionState,
    pub devices: Vec<BatteryDeviceState>,
    pub history: BatteryHistoryState,
    pub forecast: ChargeForecast,
    pub error: Option<String>,
}

/// [`BatteryState`] as texts, ready to show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryDisplay {
    pub percentage: String,
    pub power: String,
    /// `None` while there is nothing to estimate: plugged in and not charging.
    pub estimate: Option<String>,
    pub health: String,
    pub cycles: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatteryPolicyState {
    pub warning_percent: u8,
    pub critical_percent: u8,
    pub notify_warning: bool,
    pub notify_critical: bool,
    pub warning_profile: BatteryProfileAction,
    pub critical_profile: BatteryProfileAction,
    pub recovery_margin_percent: u8,
    pub notify_when_full: bool,
    /// Legacy compatibility summary; new clients use the per-level actions.
    pub auto_power_saver: bool,
}

impl Default for BatteryPolicyState {
    fn default() -> Self {
        Self {
            warning_percent: 25,
            critical_percent: 12,
            notify_warning: true,
            notify_critical: true,
            warning_profile: BatteryProfileAction::PowerSaver,
            critical_profile: BatteryProfileAction::PowerSaver,
            recovery_margin_percent: 3,
            notify_when_full: true,
            auto_power_saver: true,
        }
    }
}

/// What becomes of the power profile at a low level. It is also in the file with the settings of
/// the battery, and its names are those of the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryProfileAction {
    KeepCurrent,
    #[default]
    PowerSaver,
    Balanced,
    Performance,
}

impl BatteryProfileAction {
    /// `None` keeps the profile as it is.
    pub const fn profile(self) -> Option<&'static str> {
        match self {
            Self::KeepCurrent => None,
            Self::PowerSaver => Some("power-saver"),
            Self::Balanced => Some("balanced"),
            Self::Performance => Some("performance"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryOperationState {
    pub kind: String,
    pub battery_id: String,
    pub phase: String,
    pub started_unix_ms: u64,
    pub expires_unix_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryDeviceState {
    pub display: Option<DeviceDisplay>,
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub serial: String,
    pub present: bool,
    pub percentage: u8,
    pub state: String,
    pub power_watts: f64,
    pub energy_now_wh: Option<f64>,
    pub energy_full_wh: Option<f64>,
    pub energy_full_design_wh: Option<f64>,
    pub voltage_volts: Option<f64>,
    pub health_percent: Option<u8>,
    pub cycles: Option<u32>,
    pub protection: BatteryProtectionState,
}

/// [`BatteryDeviceState`] as texts, ready to show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDisplay {
    pub energy_now: String,
    pub energy_full: String,
    pub energy_design: String,
    pub desired_range: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryProtectionState {
    pub supported: bool,
    pub backend: String,
    pub managed: bool,
    pub enabled: bool,
    pub start_percent: Option<u8>,
    pub end_percent: Option<u8>,
    pub desired_start_percent: Option<u8>,
    pub desired_end_percent: Option<u8>,
    pub desired_enabled: bool,
    pub thresholds_verified: bool,
    pub charge_once_active: bool,
    pub supports_start: bool,
    pub supports_end: bool,
    pub supports_charge_behaviour: bool,
    pub charge_behaviour: Option<String>,
    pub available_behaviours: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChargeForecast {
    pub duration_label: String,
    pub limit: Option<u8>,
    pub target: u8,
    pub percentage: u8,
    pub seconds: f64,
    pub estimating: bool,
    pub status: String,
    pub approximate: bool,
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatteryHistoryState {
    pub retention_days: u8,
    pub last_charge_timestamp_ms: u64,
    pub latest_timestamp_ms: u64,
    /// Time represented by the graph after periods when the daemon was not
    /// observing the laptop have been removed.
    pub active_duration_ms: u64,
    pub points: Vec<BatteryHistoryPoint>,
    /// Latest observation, including readings between persisted history buckets.
    pub current_point: Option<BatteryHistoryPoint>,
    pub energy: EnergyHistory,
}

/// It is also in the file of the history, and may lack there what came later.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryHistoryPoint {
    /// Wall-clock time, retained for labels and tooltips.
    pub timestamp_ms: u64,
    /// X coordinate on the compact, active-only graph timescale.
    pub active_time_ms: u64,
    /// Whether a line may be drawn from the preceding point. False marks a
    /// daemon restart, suspend, shutdown, or other observation gap.
    pub continuous: bool,
    /// One of `charging`, `discharging`, or `holding`.
    pub mode: String,
    pub percentage: u8,
    pub power_watts: f64,
    pub power_valid: Option<bool>,
    pub time_to_full_seconds: Option<u64>,
    pub charging: bool,
    pub plugged: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnergyHistory {
    pub bars: Vec<EnergyBin>,
    pub maximum: f64,
    pub total_wh: f64,
    pub interval_ms: u64,
    pub active_duration_ms: u64,
    pub observed_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnergyBin {
    pub x0: f64,
    pub x1: f64,
    pub value: f64,
    pub observed_ms: u64,
}

/// How far back from the last observation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Window {
    #[default]
    SixHours,
    Day,
    Week,
}

impl Window {
    pub const ALL: [Self; 3] = [Self::SixHours, Self::Day, Self::Week];

    #[must_use]
    pub const fn hours(self) -> u16 {
        match self {
            Self::SixHours => 6,
            Self::Day => 24,
            Self::Week => 168,
        }
    }
}

/// The whole history, and a window of it as a chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryView {
    pub history: BatteryHistoryState,
    pub window: Window,
    pub chart: Chart,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    pub percentage: Series,
    pub power: Series,
}

/// One line of the chart: segments with nothing between them where nothing was measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub segments: Vec<Vec<Point>>,
    pub breaks: Vec<Break>,
    pub maximum: f64,
    pub axis_maximum: f64,
    pub tick_labels: Vec<String>,
    pub active_duration_ms: u64,
    pub duration_label: String,
    pub has_active_timeline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// From 0 to 1 over the time that was observed.
    pub x: f64,
    pub value: f64,
    pub timestamp_ms: u64,
    pub charging: bool,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Break {
    pub from: Point,
    pub to: Point,
}

/// Which battery; without one, the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryRequest {
    pub battery_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdRequest {
    pub battery_id: String,
    pub start_percent: u8,
    pub end_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectionRequest {
    pub battery_id: Option<String>,
    pub enabled: bool,
    /// Both or none; none keeps the saved ones.
    pub start_percent: Option<u8>,
    pub end_percent: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InhibitionRequest {
    pub battery_id: Option<String>,
    pub enabled: bool,
}

/// Only what is given is changed, and something must be. Without anything `warning_percent` is
/// named as missing, for all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertPolicyRequest {
    pub warning_percent: Option<u8>,
    pub critical_percent: Option<u8>,
    pub notify_when_full: Option<bool>,
    /// The older form of both profiles: `power-saver` or `keep-current`.
    pub auto_power_saver: Option<bool>,
    pub notify_warning: Option<bool>,
    pub notify_critical: Option<bool>,
    pub warning_profile: Option<BatteryProfileAction>,
    pub critical_profile: Option<BatteryProfileAction>,
}

/// The state after a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub battery: BatteryState,
    /// What the battery reported after thresholds were written.
    pub operation: Option<ThresholdOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdOutcome {
    pub battery_id: String,
    pub start_percent: u8,
    pub end_percent: u8,
    /// Whether these are the ones that were asked for.
    pub verified: bool,
}

/// Why the battery is not as it was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChanged {
    /// There is no such battery, or none at all.
    NoBattery,
    /// Only a computer that is plugged in can do that.
    NotPlugged,
    /// This battery cannot do that.
    NotSupported,
    /// It is being charged to the full once, calibrated, or kept from charging, and that has to
    /// end first.
    Occupied,
    /// What should end does not go on.
    NotRunning,
    /// There is no such power profile on this computer.
    NoProfile,
    /// The person, or the rules of the system, did not allow it.
    NotAllowed,
    /// The program that writes to the battery is not there, so nothing was written.
    NoHelper,
    /// It was cancelled before anything was done to the battery. Only an operation says it.
    Cancelled,
}

fn first_battery() -> BatteryRequest {
    BatteryRequest {
        battery_id: Some("BAT0".into()),
    }
}

const EFFECT: MethodPolicy = slow_effect("battery");

// None of these asks for a password. For that, see `operations`.
shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::PowerDaemon];
    table: 1;
    methods {
        BatteryHistory {
            name: "battery.history", params: Window, result: HistoryView,
            handler: battery_history, policy: READ, example: Window::Day,
            result_example: examples::battery_history(),
        }
        SetThresholds {
            name: "battery.setThresholds", params: ThresholdRequest, result: Changed,
            refuses: NotChanged, handler: set_thresholds, policy: EFFECT,
            example: ThresholdRequest {
                battery_id: "BAT0".into(), start_percent: 75, end_percent: 80,
            },
            result_example: examples::changed(),
        }
        SetProtection {
            name: "battery.setProtection", params: ProtectionRequest, result: Changed,
            refuses: NotChanged, handler: set_protection, policy: EFFECT,
            example: ProtectionRequest {
                battery_id: Some("BAT0".into()), enabled: true, start_percent: Some(75),
                end_percent: Some(80),
            },
        }
        ChargeOnce {
            name: "battery.chargeOnce", params: BatteryRequest, result: Changed,
            refuses: NotChanged, handler: charge_once, policy: EFFECT, example: first_battery(),
        }
        SetChargingInhibited {
            name: "battery.setChargingInhibited", params: InhibitionRequest, result: Changed,
            refuses: NotChanged, handler: set_charging_inhibited, policy: EFFECT,
            example: InhibitionRequest { battery_id: Some("BAT0".into()), enabled: true },
        }
        StartCalibration {
            name: "battery.startCalibration", params: BatteryRequest, result: Changed,
            refuses: NotChanged, handler: start_calibration, policy: EFFECT,
            example: first_battery(),
        }
        CancelCalibration {
            name: "battery.cancelCalibration", params: BatteryRequest, result: Changed,
            refuses: NotChanged, handler: cancel_calibration, policy: EFFECT,
            example: first_battery(),
        }
        SetAlertPolicy {
            name: "battery.setAlertPolicy", params: AlertPolicyRequest, result: Changed,
            refuses: NotChanged, handler: set_alert_policy, policy: EFFECT,
            example: AlertPolicyRequest {
                warning_percent: Some(25), critical_percent: Some(12),
                notify_when_full: Some(true), auto_power_saver: None,
                notify_warning: Some(true), notify_critical: Some(true),
                warning_profile: Some(BatteryProfileAction::PowerSaver),
                critical_profile: Some(BatteryProfileAction::PowerSaver),
            },
        }
    }
    streams {
        /// Every step is told to a caller that keeps up: the phases of a charge are shown.
        BatteryChanged {
            name: "battery.changed", state: Published<BatteryState>, handler: battery_changed,
            example: Published::example(examples::battery()),
        }
    }
}
