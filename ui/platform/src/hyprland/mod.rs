//! Hyprland's own protocols and sockets.

pub(crate) mod foreign;
pub(crate) mod grab;
pub(crate) mod ipc;
pub(crate) mod shortcuts;

/// Generates the client side of a protocol file.
macro_rules! protocol {
    ($name:ident, $file:literal) => {
        pub(super) mod $name {
            #![allow(
                missing_docs,
                non_camel_case_types,
                non_upper_case_globals,
                dead_code,
                unused,
                clippy::all,
                clippy::undocumented_unsafe_blocks
            )]
            use wayland_client;
            use wayland_client::protocol::*;

            pub mod __interfaces {
                use wayland_client::protocol::__interfaces::*;
                wayland_scanner::generate_interfaces!($file);
            }
            use self::__interfaces::*;
            wayland_scanner::generate_client_code!($file);
        }
    };
}
protocol!(focus_grab_v1, "protocols/hyprland-focus-grab-v1.xml");
protocol!(
    global_shortcuts_v1,
    "protocols/hyprland-global-shortcuts-v1.xml"
);
