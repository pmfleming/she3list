//! The names of the streams of all five daemons. They also name the states in the store.
use bar_api::{
    activity::{ActivityChanged, location::TimezoneChanged},
    compositor::{
        PreferencesChanged, WorkAreaChanged, displays::DisplaysChanged,
        workspaces::WorkspacesChanged,
    },
    notifications::{active::NotificationActiveChanged, settings::NotificationsChanged},
    power::{
        battery::BatteryChanged,
        profile::PowerProfileChanged,
        sleep::{PowerSleepChanged, SleepPolicyChanged},
    },
    status::{
        HardwareChanged, audio::AudioChanged, brightness::BrightnessChanged, media::MediaChanged,
        theme::ThemeChanged,
    },
};
use shelllist_daemon_core::api::Watch;

pub(crate) const ACTIVITY: &str = ActivityChanged::NAME;
pub(crate) const AUDIO: &str = AudioChanged::NAME;
pub(crate) const BATTERY: &str = BatteryChanged::NAME;
pub(crate) const BRIGHTNESS: &str = BrightnessChanged::NAME;
pub(crate) const COMPOSITOR: &str = PreferencesChanged::NAME;
pub(crate) const DISPLAY_POLICY: &str = DisplaysChanged::NAME;
pub(crate) const MEDIA: &str = MediaChanged::NAME;
pub(crate) const NOTIFICATIONS: &str = NotificationsChanged::NAME;
pub(crate) const NOTIFICATION_ACTIVE: &str = NotificationActiveChanged::NAME;
pub(crate) const OSD_HARDWARE: &str = HardwareChanged::NAME;
pub(crate) const POWER_PROFILE: &str = PowerProfileChanged::NAME;
pub(crate) const POWER_SLEEP: &str = PowerSleepChanged::NAME;
pub(crate) const SLEEP_POLICY: &str = SleepPolicyChanged::NAME;
pub(crate) const THEME: &str = ThemeChanged::NAME;
pub(crate) const TIMEZONE: &str = TimezoneChanged::NAME;
pub(crate) const WORKAREA: &str = WorkAreaChanged::NAME;
pub(crate) const WORKSPACES: &str = WorkspacesChanged::NAME;
