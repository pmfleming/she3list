//! The five programs that speak this protocol, and which of them has what.
use shelllist_daemon_core::{ApiIdentity, Target};

use crate::stream;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Bar,
    Notifications,
    Power,
    Compositor,
    Activity,
}

impl Component {
    pub const ALL: [Self; 5] = [
        Self::Bar,
        Self::Notifications,
        Self::Power,
        Self::Compositor,
        Self::Activity,
    ];

    /// The name of the program. Its socket is `<name>.sock` in `$XDG_RUNTIME_DIR`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bar => "bar-daemon",
            Self::Notifications => "notification-daemon",
            Self::Power => "power-daemon",
            Self::Compositor => "compositor-daemon",
            Self::Activity => "activity-daemon",
        }
    }

    /// The same messages go over D-Bus, at [`crate::OBJECT_PATH`].
    pub const fn bus_name(self) -> &'static str {
        match self {
            Self::Bar => "org.laufan.BarStatusDaemon",
            Self::Notifications => "org.laufan.BarNotificationDaemon",
            Self::Power => "org.laufan.BarPowerDaemon",
            Self::Compositor => "org.laufan.BarCompositorDaemon",
            Self::Activity => "org.laufan.BarActivityDaemon",
        }
    }

    /// The longest line it reads.
    // The 4 MiB catalog budget counts decoded strings. JSON escaping can grow
    // those strings sixfold; leave bounded room for fields and the outer record.
    pub const fn request_bytes(self) -> usize {
        if matches!(self, Self::Bar) {
            32 * 1024 * 1024
        } else {
            1024 * 1024
        }
    }

    pub fn stream_owner(name: &str) -> Option<Self> {
        stream::find(name).map(|stream| stream.component)
    }

    pub fn owns_stream(self, name: &str) -> bool {
        Self::stream_owner(name) == Some(self)
    }

    /// The owner of every method except `bar.snapshot`, which each owner that speaks lines
    /// serves.
    pub fn method_owner(name: &str) -> Self {
        let any = |prefixes: &[&str]| prefixes.iter().any(|prefix| name.starts_with(prefix));
        if any(&["notifications."]) {
            Self::Notifications
        } else if any(&["battery.", "powerProfile.", "powerSleep."]) {
            Self::Power
        } else if any(&[
            "workspace.",
            "displayPolicy.",
            "displayFocus.",
            "displayLayout.",
            "displayProfiles.",
        ]) {
            Self::Compositor
        } else if any(&["agenda.", "activity.", "locations.", "location.", "todos."]) {
            Self::Activity
        } else {
            Self::Bar
        }
    }

    pub fn owns_method(self, name: &str) -> bool {
        match name {
            "bar.snapshot" => !matches!(self, Self::Power | Self::Activity),
            _ => Self::method_owner(name) == self,
        }
    }

    pub fn streams(self) -> Vec<&'static str> {
        crate::STREAMS
            .iter()
            .copied()
            .filter(|stream| self.owns_stream(stream))
            .collect()
    }
}

macro_rules! targets {
    ($($target:ident is $component:ident;)+) => {
        $(#[doc = concat!("[`Component::", stringify!($component), "`] as a type.")]
        #[derive(Debug, Clone, Copy)]
        pub struct $target;
        impl Target for $target {
            const API: ApiIdentity = crate::API;
            const SOCKET: &'static str = Component::$component.name();
        })+
    };
}

// A connection to one of them takes its own methods and no others. The others
// speak no lines any more, see [`crate::PowerDaemon`] and [`crate::ActivityDaemon`].
targets! {
    BarDaemon is Bar;
    NotificationDaemon is Notifications;
    CompositorDaemon is Compositor;
}
