//! The streams: what each is called in a subscription and in a snapshot, and who has it.
use crate::Component;

/// Complete Material Tonal Spot role-to-hex map changed.
pub const THEME: &str = "theme.changed";

/// Media player state changed.
pub const MEDIA: &str = "media.changed";
/// Audio state changed.
pub const AUDIO: &str = "audio.changed";
/// Backlight state changed.
pub const BRIGHTNESS: &str = "brightness.changed";

/// Keyboard LED, keyboard backlight, or privacy hardware state changed.
pub const OSD_HARDWARE: &str = "osd-hardware.changed";
/// Update readiness changed.
pub const UPDATES: &str = "updates.changed";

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

static ALL: [Stream; 6] = TABLE;
const TABLE: [Stream; 6] = {
    use Component::Bar;
    [
        state(THEME, "theme", Bar),
        state(MEDIA, "media", Bar),
        state(AUDIO, "audio", Bar),
        state(BRIGHTNESS, "brightness", Bar),
        ordered(state(OSD_HARDWARE, "osd_hardware", Bar)),
        state(UPDATES, "updates", Bar),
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
