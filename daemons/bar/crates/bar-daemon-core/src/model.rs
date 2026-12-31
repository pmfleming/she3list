use serde::{Deserialize, Serialize};

use crate::activity::notifications::model::{NotificationActiveState, NotificationState};

pub(crate) use crate::activity::model::ActivityState;
pub(crate) use bar_api::activity::location::{
    AcceptedLocation, LocationControl, LocationSource, TimezoneState,
};
pub(crate) use bar_api::power::battery::{
    BatteryDeviceState, BatteryHistoryPoint, BatteryHistoryState, BatteryOperationState,
    BatteryPolicyState, BatteryProfileAction, BatteryProtectionState, BatteryState, ChargeForecast,
    EnergyBin, EnergyHistory,
};
pub(crate) use bar_api::status::media::{
    MediaContentType, MediaContentTypeSource, MediaControlMode, MediaPlayer, MediaSource,
    MediaSourceService, MediaState,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct BarSnapshot {
    // Carried with cloned snapshots, but added to each wire projection only.
    #[serde(skip)]
    pub publications: std::collections::BTreeMap<String, bar_api::Publication>,
    #[serde(default)]
    pub theme: crate::theme::ThemeRoles,
    pub activity: ActivityState,
    pub workspaces: WorkspaceState,
    #[serde(default)]
    pub workarea: WorkAreaState,
    #[serde(default)]
    pub compositor: CompositorState,
    pub media: MediaState,
    pub audio: AudioState,
    pub brightness: BrightnessState,
    pub battery: BatteryState,
    pub power_profile: PowerProfileState,
    pub power_sleep: PowerSleepState,
    #[serde(default)]
    pub sleep_policy: crate::sleep_policy::SleepPolicyState,
    #[serde(default)]
    pub display_policy: crate::display_policy::DisplayPolicyState,
    pub osd_hardware: OsdHardwareState,
    pub notifications: NotificationState,
    pub notification_active: NotificationActiveState,
    pub updates: UpdateState,
    pub timezone: TimezoneState,
}

// Snapshot data must not depend on the effectful compositor monitors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WorkAreaState {
    pub available: bool,
    pub revision: u64,
    pub monitors: std::collections::BTreeMap<String, shelllist_hyprland::work_area::Insets>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CompositorState {
    pub available: bool,
    pub revision: u64,
    /// None until a successful observation; retained (but unavailable) on error.
    pub animations_enabled: Option<bool>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PowerSleepState {
    pub available: bool,
    pub can_suspend: String,
    pub can_hibernate: String,
    pub preparing_for_sleep: bool,
    /// Monotonic within this daemon lifetime; survives telemetry refreshes.
    #[serde(default)]
    pub resume_generation: u64,
    #[serde(default)]
    pub operation: SleepOperation,
    pub lock_before_sleep: bool,
    /// True only when logind reports this daemon's temporary sleep inhibitor.
    #[serde(default)]
    pub keep_awake: bool,
    pub inhibitors: Vec<SleepInhibitor>,
    #[serde(default)]
    pub diagnostics: crate::sleep::diagnostics::SleepDiagnostics,
    pub error: Option<String>,
}

/// Public sleep outcome data; tracking and lease ownership stay in the sleep domain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SleepOperation {
    pub id: u64,
    pub action: String,
    pub phase: String,
    pub job: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SleepInhibitor {
    pub what: String,
    pub who: String,
    pub why: String,
    pub mode: String,
    pub uid: u32,
    pub pid: u32,
}

pub(crate) use shelllist_update_status::api::UpdateState;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub(crate) struct PowerProfileState {
    pub available: bool,
    pub profile: String,
    pub driver: String,
    pub profiles: Vec<PowerProfile>,
    /// Explicit manual-cycle target; absent when the current state cannot cycle.
    pub next_manual_profile: Option<String>,
    pub performance_degraded: String,
    pub version: String,
    pub battery_aware: Option<bool>,
    pub actions: Vec<PowerProfileAction>,
    pub active_holds: Vec<PowerProfileHold>,
    #[serde(default)]
    pub battery_automation: BatteryAutomationState,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub(crate) struct PowerProfile {
    pub name: String,
    pub driver: String,
    pub platform_driver: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub(crate) struct PowerProfileAction {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub(crate) struct PowerProfileHold {
    pub application_id: String,
    pub profile: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub(crate) struct BatteryAutomationState {
    pub level: String,
    pub status: String,
    pub profile: String,
    pub error: Option<String>,
}

pub(crate) use bar_api::status::{
    audio::AudioState, brightness::BrightnessState, osd_hardware::OsdHardwareState,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WorkspaceState {
    #[serde(default)]
    pub lifecycle: crate::workspace::View,
    pub available: bool,
    pub focused_monitor: Option<String>,
    pub active_window: Option<ActiveWindow>,
    pub monitors: Vec<MonitorState>,
    pub workspaces: Vec<Workspace>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ActiveWindow {
    pub address: String,
    pub title: String,
    pub class_name: String,
    pub initial_class: String,
    pub workspace_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_address: Option<String>,
    pub fullscreen: bool,
    pub floating: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct MonitorState {
    pub id: i64,
    pub name: String,
    pub focused: bool,
    pub active_workspace_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_workspace_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Workspace {
    pub id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub name: String,
    pub monitor: String,
    pub windows: u32,
    pub urgent: bool,
    pub fullscreen: bool,
    pub last_window_title: String,
}
