//! What a daemon knows, and the types of the api under the names that the code inside has for
//! them.
use std::collections::BTreeMap;

pub(crate) use crate::activity::model::ActivityState;
use crate::activity::notifications::model::{NotificationActiveState, NotificationState};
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
pub(crate) use bar_api::status::{
    OsdHardwareState,
    audio::AudioState,
    brightness::BrightnessState,
    media::{
        MediaContentType, MediaContentTypeSource, MediaSource, MediaSourceService, MediaState,
    },
    theme::ThemeRoles,
};

/// The state of every stream. Each daemon only fills in its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BarSnapshot {
    /// By the name of the stream.
    pub publications: BTreeMap<&'static str, bar_api::published::Publication>,
    pub theme: ThemeRoles,
    pub activity: ActivityState,
    pub workspaces: WorkspaceState,
    pub workarea: WorkAreaState,
    pub compositor: PreferenceState,
    pub media: MediaState,
    pub audio: AudioState,
    pub brightness: BrightnessState,
    pub battery: BatteryState,
    pub power_profile: PowerProfileState,
    pub power_sleep: PowerSleepState,
    pub sleep_policy: SleepPolicyState,
    pub display_policy: crate::display_policy::DisplayPolicyState,
    pub osd_hardware: OsdHardwareState,
    pub notifications: NotificationState,
    pub notification_active: NotificationActiveState,
    pub timezone: TimezoneState,
}
