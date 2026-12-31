//! Global shortcuts through `hyprland_global_shortcuts_v1`.
//!
//! The program only says which shortcuts exist. Which keys press them is up to
//! the Hyprland configuration: `hl.dsp.global("app:id")`. GPUI 0.3 has no global
//! shortcuts on Wayland; the canary `no_global_shortcuts` fails when it does. Then
//! this file and `hyprland/shortcuts.rs` can go.

use anyhow::Result;
use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{App, SharedString, Task};

use crate::hyprland::shortcuts::Connection;

/// A shortcut to offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    /// Its name in the configuration, after the colon.
    pub id: SharedString,
    /// What it does, shown by Hyprland.
    pub description: SharedString,
}

/// Something a shortcut did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutEvent {
    /// It was pressed.
    Pressed(SharedString),
    /// It was let go.
    Released(SharedString),
    /// Hyprland ended the connection. No more presses will come.
    Lost(String),
}

/// Offered shortcuts. Dropping this withdraws them.
#[must_use = "dropping this withdraws the shortcuts"]
pub struct Shortcuts {
    // Before the task: the thread must not send to nobody.
    _connection: Connection,
    _events: Task<()>,
}

impl Shortcuts {
    /// Offers `shortcuts` under the name `app` and calls `each` for every event.
    /// Fails when the compositor has no such shortcuts.
    ///
    /// A second copy of the program may offer the same ones: Hyprland 0.57 then
    /// sends each press to both, though the protocol promises an error. So the
    /// shell itself must see to it that it runs once.
    pub fn offer(
        app: &str,
        shortcuts: &[Shortcut],
        mut each: impl FnMut(ShortcutEvent, &mut App) + 'static,
        cx: &App,
    ) -> Result<Self> {
        let (sender, mut events) = unbounded();
        let connection = Connection::open(app, shortcuts, sender)?;
        let events = cx.spawn(async move |cx| {
            while let Some(event) = events.next().await {
                cx.update(|cx| each(event, cx));
            }
        });
        Ok(Self {
            _connection: connection,
            _events: events,
        })
    }
}
