//! What a state says when the monitor behind it has stopped.
use bar_api::compositor::displays::DisplayPolicyState;

use crate::model::{BarSnapshot, ThemeRoles};

/// A state with a word about whether it can be relied on.
pub(crate) trait Observed {
    fn failed(&mut self, reason: &str);
}

macro_rules! observed {
    ($($stream:ident => $field:ident: $state:ty;)+) => {
        $(impl Observed for $state {
            fn failed(&mut self, reason: &str) {
                self.available = false;
                self.error = Some(reason.into());
            }
        })+

        /// The same for the state of one stream in a snapshot.
        pub(super) fn fail(snapshot: &mut BarSnapshot, stream: &str, reason: &str) {
            use crate::stream;
            match stream {
                $(stream::$stream => snapshot.$field.failed(reason),)+
                stream::DISPLAY_POLICY => snapshot.display_policy.failed(reason),
                stream::THEME => snapshot.theme.failed(reason),
                other => unreachable!("no state for {other}"),
            }
        }
    };
}

impl<O> Observed for DisplayPolicyState<O> {
    fn failed(&mut self, reason: &str) {
        self.available = false;
        self.error = Some(reason.into());
    }
}

/// The colours are set and not observed, so nothing behind them can stop.
impl Observed for ThemeRoles {
    fn failed(&mut self, _: &str) {}
}

observed! {
    ACTIVITY => activity: crate::model::ActivityState;
    AUDIO => audio: crate::model::AudioState;
    BATTERY => battery: crate::model::BatteryState;
    BRIGHTNESS => brightness: crate::model::BrightnessState;
    COMPOSITOR => compositor: crate::model::PreferenceState;
    MEDIA => media: crate::model::MediaState;
    NOTIFICATIONS => notifications: crate::activity::notifications::model::NotificationState;
    NOTIFICATION_ACTIVE => notification_active:
        crate::activity::notifications::model::NotificationActiveState;
    OSD_HARDWARE => osd_hardware: crate::model::OsdHardwareState;
    POWER_PROFILE => power_profile: crate::model::PowerProfileState;
    POWER_SLEEP => power_sleep: crate::model::PowerSleepState;
    SLEEP_POLICY => sleep_policy: crate::model::SleepPolicyState;
    TIMEZONE => timezone: crate::model::TimezoneState;

    WORKAREA => workarea: crate::model::WorkAreaState;
    WORKSPACES => workspaces: crate::model::WorkspaceState;
}
