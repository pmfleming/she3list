//! The only `unsafe` code of this crate: using GPUI's Wayland connection.
//!
//! A surface can only be named by the client that made it, so a second
//! connection cannot grab the focus for a GPUI window. GPUI hands out its
//! `wl_display` and `wl_surface` pointers through `raw-window-handle`, and
//! libwayland allows several event queues on one display. So a queue of our own
//! runs beside GPUI's.

use anyhow::{Result, anyhow, bail};
use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy as _};

/// GPUI's connection, seen as ours.
///
/// The caller must have dropped it, with everything made from it, before GPUI
/// closes the display. [`super::grab::shut_down`] does that when the application
/// quits.
pub(super) fn connection(window: &Window) -> Result<Connection> {
    let handle =
        HasDisplayHandle::display_handle(window).map_err(|error| anyhow!("no display: {error}"))?;
    let RawDisplayHandle::Wayland(display) = handle.as_raw() else {
        bail!("not a Wayland display");
    };
    // SAFETY: the pointer comes from a live GPUI window, so it is a valid
    // `wl_display`. GPUI keeps it open until the application has quit, and by
    // then `shut_down` has dropped this backend. A foreign backend never closes
    // the display itself.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    Ok(Connection::from_backend(backend))
}

/// The surface of a window, as an object of `connection`, which must be GPUI's.
/// Use it at once: it is not valid after the window has closed.
pub(super) fn surface(connection: &Connection, window: &Window) -> Result<WlSurface> {
    // `Window` has its own `window_handle` with another meaning.
    let handle =
        HasWindowHandle::window_handle(window).map_err(|error| anyhow!("no surface: {error}"))?;
    let RawWindowHandle::Wayland(surface) = handle.as_raw() else {
        bail!("not a Wayland window");
    };
    // SAFETY: the pointer comes from the window borrowed here, so the
    // `wl_surface` is alive, and the interface is the right one for it.
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) };
    Ok(WlSurface::from_id(connection, id?)?)
}
