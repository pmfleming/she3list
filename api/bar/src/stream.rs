//! The streams: what each is called in a subscription and in a snapshot, and who has it.
use crate::Component;

/// Complete Material Tonal Spot role-to-hex map changed.
pub const THEME: &str = "theme.changed";
/// Activity summary changed.
pub const ACTIVITY: &str = "activity.changed";
/// Workspace state changed.
pub const WORKSPACES: &str = "workspaces.changed";
pub const WORKAREA: &str = "workarea.changed";
/// Observed compositor preferences or their availability changed.
pub const COMPOSITOR: &str = "compositor.changed";
/// Media player state changed.
pub const MEDIA: &str = "media.changed";
/// Audio state changed.
pub const AUDIO: &str = "audio.changed";
/// Backlight state changed.
pub const BRIGHTNESS: &str = "brightness.changed";
/// Battery state changed.
pub const BATTERY: &str = "battery.changed";
/// Power profile state changed.
pub const POWER_PROFILE: &str = "power-profile.changed";
/// Sleep capability or inhibitor state changed.
pub const POWER_SLEEP: &str = "power-sleep.changed";
/// Automatic sleep profiles or their runtime status changed.
pub const SLEEP_POLICY: &str = "sleep-policy.changed";
/// Laptop display preference or docking recovery status changed.
pub const DISPLAY_POLICY: &str = "display-policy.changed";
/// Keyboard LED, keyboard backlight, or privacy hardware state changed.
pub const OSD_HARDWARE: &str = "osd-hardware.changed";
/// Notification summary changed.
pub const NOTIFICATIONS: &str = "notifications.changed";
/// Active notification collection changed.
pub const NOTIFICATION_ACTIVE: &str = "notifications.active.changed";
/// Update readiness changed.
pub const UPDATES: &str = "updates.changed";
/// System timezone changed.
pub const TIMEZONE: &str = "timezone.changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    pub name: &'static str,
    /// The field of [`crate::Snapshot`] with the state of this stream.
    pub snapshot_key: &'static str,
    pub component: Component,
    /// Every state is delivered, in order, until a [`crate::events::Data::Gap`] says
    /// otherwise. Of the other streams a slow reader gets only the newest state.
    pub ordered: bool,
}

const fn state(name: &'static str, snapshot_key: &'static str, component: Component) -> Stream {
    Stream {
        name,
        snapshot_key,
        component,
        ordered: false,
    }
}

const fn ordered(stream: Stream) -> Stream {
    Stream {
        ordered: true,
        ..stream
    }
}

static ALL: [Stream; 18] = TABLE;
const TABLE: [Stream; 18] = {
    use Component::{Activity, Bar, Compositor, Notifications, Power};
    [
        state(THEME, "theme", Bar),
        state(ACTIVITY, "activity", Activity),
        state(WORKSPACES, "workspaces", Compositor),
        state(WORKAREA, "workarea", Compositor),
        state(COMPOSITOR, "compositor", Compositor),
        state(MEDIA, "media", Bar),
        state(AUDIO, "audio", Bar),
        state(BRIGHTNESS, "brightness", Bar),
        ordered(state(BATTERY, "battery", Power)),
        state(POWER_PROFILE, "power_profile", Power),
        ordered(state(POWER_SLEEP, "power_sleep", Power)),
        state(SLEEP_POLICY, "sleep_policy", Power),
        state(DISPLAY_POLICY, "display_policy", Compositor),
        ordered(state(OSD_HARDWARE, "osd_hardware", Bar)),
        state(NOTIFICATIONS, "notifications", Notifications),
        ordered(state(
            NOTIFICATION_ACTIVE,
            "notification_active",
            Notifications,
        )),
        state(UPDATES, "updates", Bar),
        state(TIMEZONE, "timezone", Activity),
    ]
};

pub(crate) const NAMES: [&str; TABLE.len()] = {
    let mut names = [""; TABLE.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = TABLE[i].name;
        i += 1;
    }
    names
};

pub fn all() -> impl Iterator<Item = &'static Stream> {
    ALL.iter()
}

pub fn find(name: &str) -> Option<&'static Stream> {
    all().find(|stream| stream.name == name)
}
