//! Everything between GPUI and Hyprland.
//!
//! | Module | What it does |
//! |---|---|
//! | [`safety`] | Nobody takes the keyboard without a [`safety::KeyboardPermit`]. |
//! | [`surface`] | A layer-shell window; closes and reopens when it must. |
//! | [`bars`] | One such window per monitor, following hotplug. |
//! | [`panel`] | One that takes the keyboard and closes on a press outside. |
//! | [`monitors`] | What the monitors really look like, read from Hyprland. |
//! | [`shortcuts`] | Global shortcuts. |
//! | [`events`] | Messages from the background to GPUI's thread. |
//!
//! `hyprland::foreign` holds the only `unsafe` code. Workarounds for things GPUI
//! lacks say which test fails once GPUI has them; `ui/README.md` lists them.

pub mod bars;
pub mod events;
mod hyprland;
pub mod monitors;
pub mod panel;
pub mod safety;
pub mod shortcuts;
pub mod surface;

pub use hyprland::grab::is_supported as grab_is_supported;

/// Begins to follow the monitors. Call once, before anything else of this crate,
/// inside `Application::run`.
pub fn init(cx: &mut gpui::App) {
    monitors::init(cx);
    cx.on_app_quit(|cx| {
        hyprland::grab::shut_down(cx);
        async {}
    })
    .detach();
}
