//! The colours of the shell, made from one.
use std::fmt;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, socket::Never};

use super::effect;
use crate::published::Published;

/// A colour that hides everything behind it.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colour {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Colour {
    /// As it is usually written, such as `0x65558f`.
    #[must_use]
    pub const fn new(rgb: u32) -> Self {
        let [_, red, green, blue] = rgb.to_be_bytes();
        Self { red, green, blue }
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { red, green, blue } = self;
        write!(formatter, "#{red:02x}{green:02x}{blue:02x}")
    }
}

impl fmt::Debug for Colour {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

macro_rules! roles {
    ($($role:ident: $colour:literal;)+) => {
        /// The colour of every role. Until a theme is set they are the light ones of the seed
        /// `#6750a4`.
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        pub struct ThemeRoles {
            $(pub $role: Colour,)+
        }

        impl Default for ThemeRoles {
            fn default() -> Self {
                Self { $($role: Colour::new($colour),)+ }
            }
        }
    };
}

roles! {
    error: 0xba1a1a;
    error_container: 0xffdad6;
    on_error: 0xffffff;
    on_error_container: 0x93000a;
    on_primary: 0xffffff;
    on_primary_container: 0x4d3d75;
    on_secondary: 0xffffff;
    on_secondary_container: 0x4a4458;
    on_success: 0xffffff;
    on_surface: 0x1d1b20;
    on_surface_variant: 0x49454e;
    on_tertiary: 0xffffff;
    on_tertiary_container: 0x633b48;
    on_warning: 0xffffff;
    outline: 0x7a757f;
    outline_variant: 0xcac4cf;
    primary: 0x65558f;
    primary_container: 0xe9ddff;
    secondary: 0x625b71;
    secondary_container: 0xe8def8;
    success: 0x3c6839;
    surface: 0xfdf7ff;
    surface_container: 0xf2ecf4;
    surface_container_high: 0xece6ee;
    surface_container_highest: 0xe6e0e9;
    surface_container_low: 0xf8f2fa;
    surface_container_lowest: 0xffffff;
    tertiary: 0x7e5260;
    tertiary_container: 0xffd9e3;
    warning: 0x78590c;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeRequest {
    /// The colour that the others are made from.
    pub seed: Colour,
    pub dark: bool,
}

const EXAMPLE: ThemeRequest = ThemeRequest {
    seed: Colour::new(0x6750a4),
    dark: false,
};

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "theme");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::BarDaemon];
    table: 21;
    methods {
        /// Everybody who watches [`ThemeChanged`] gets them.
        Configure {
            name: "theme.configure", params: ThemeRequest, result: ThemeRoles, refuses: Never,
            handler: configure, policy: effect("theme"), example: EXAMPLE,
            result_example: ThemeRoles::default(),
        }
        /// To look at them only.
        Resolve {
            name: "theme.resolve", params: ThemeRequest, result: ThemeRoles, refuses: Never,
            handler: resolve, policy: READ, example: EXAMPLE,
        }
    }
    streams {
        ThemeChanged {
            name: "theme.changed", state: Published<ThemeRoles>, handler: theme_changed,
            example: Published::example(ThemeRoles::default()),
        }
    }
}
