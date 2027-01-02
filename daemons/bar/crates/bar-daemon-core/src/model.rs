use serde::{Deserialize, Serialize};

use crate::activity::notifications::model::{NotificationActiveState, NotificationState};

pub(crate) use crate::activity::model::ActivityState;
pub(crate) use bar_api::activity::location::{
    AcceptedLocation, LocationControl, LocationSource, TimezoneState,
};
pub(crate) use bar_api::compositor::{
    PreferenceState, WorkAreaState,
    workspaces::{ActiveWindow, MonitorState, Workspace, WorkspaceState},
};
pub(crate) use bar_api::power::battery::{
    BatteryDeviceState, BatteryHistoryPoint, BatteryHistoryState, BatteryOperationState,
    BatteryPolicyState, BatteryProfileAction, BatteryProtectionState, BatteryState, ChargeForecast,
    EnergyBin, EnergyHistory,
};
pub(crate) use bar_api::power::profile::{
    BatteryAutomationState, PowerProfile, PowerProfileAction, PowerProfileHold, PowerProfileState,
};
pub(crate) use bar_api::power::sleep::{
    PowerSleepState, SleepInhibitor, SleepOperation, SleepPolicyState,
};
pub(crate) use bar_api::status::media::{
    MediaContentType, MediaContentTypeSource, MediaControlMode, MediaPlayer, MediaSource,
    MediaSourceService, MediaState,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct BarSnapshot {
    // Carried with cloned snapshots, but added to each wire projection only.
    #[serde(skip)]
    pub publications: std::collections::BTreeMap<&'static str, bar_api::published::Publication>,
    #[serde(default)]
    pub theme: crate::theme::ThemeRoles,
    pub activity: ActivityState,
    pub workspaces: WorkspaceState,
    #[serde(default)]
    pub workarea: WorkAreaState,
    #[serde(default)]
    pub compositor: PreferenceState,
    pub media: MediaState,
    pub audio: AudioState,
    pub brightness: BrightnessState,
    pub battery: BatteryState,
    pub power_profile: PowerProfileState,
    pub power_sleep: PowerSleepState,
    #[serde(default)]
    pub sleep_policy: SleepPolicyState,
    #[serde(default)]
    pub display_policy: crate::display_policy::DisplayPolicyState,
    pub osd_hardware: OsdHardwareState,
    pub notifications: NotificationState,
    pub notification_active: NotificationActiveState,
    pub updates: UpdateState,
    pub timezone: TimezoneState,
}

pub(crate) use shelllist_update_status::api::UpdateState;

pub(crate) use bar_api::status::{
    audio::AudioState, brightness::BrightnessState, osd_hardware::OsdHardwareState,
};
