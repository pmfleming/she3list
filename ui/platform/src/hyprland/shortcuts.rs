//! `hyprland_global_shortcuts_v1` on a connection of its own, since it needs no
//! window. A thread waits for its events.

use std::os::fd::{AsFd as _, OwnedFd};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result};
use futures::channel::mpsc::UnboundedSender;
use gpui::SharedString;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Dispatch, EventQueue, Proxy, QueueHandle};

use super::global_shortcuts_v1::hyprland_global_shortcut_v1::{Event, HyprlandGlobalShortcutV1};
use super::global_shortcuts_v1::hyprland_global_shortcuts_manager_v1::HyprlandGlobalShortcutsManagerV1;
use crate::shortcuts::{Shortcut, ShortcutEvent};

/// The connection. Dropping it withdraws the shortcuts and ends the thread.
pub(crate) struct Connection {
    stop: OwnedFd,
    thread: Option<JoinHandle<()>>,
}

impl Connection {
    pub(crate) fn open(
        app: &str,
        shortcuts: &[Shortcut],
        events: UnboundedSender<ShortcutEvent>,
    ) -> Result<Self> {
        let connection = wayland_client::Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let manager: HyprlandGlobalShortcutsManagerV1 = globals
            .bind(&handle, 1..=1, ())
            .context("this compositor has no hyprland_global_shortcuts_manager_v1")?;
        for shortcut in shortcuts {
            manager.register_shortcut(
                shortcut.id.to_string(),
                app.to_owned(),
                shortcut.description.to_string(),
                String::new(),
                &handle,
                shortcut.id.clone(),
            );
        }
        let mut state = State { events };
        // A name that is taken is a protocol error, which arrives by now.
        queue.roundtrip(&mut state).with_context(|| {
            format!("Hyprland refused the shortcuts of {app:?}; does it run twice?")
        })?;
        let stop = eventfd(0, EventfdFlags::CLOEXEC)?;
        let stopped = stop.try_clone()?;
        let thread = std::thread::Builder::new()
            .name("shortcuts".into())
            .spawn(move || {
                if let Err(error) = wait(&connection, queue, &mut state, &stopped) {
                    let lost = ShortcutEvent::Lost(format!("{error:#}"));
                    let _ = state.events.unbounded_send(lost);
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = rustix::io::write(&self.stop, &1u64.to_ne_bytes());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wait(
    connection: &wayland_client::Connection,
    mut queue: EventQueue<State>,
    state: &mut State,
    stop: &OwnedFd,
) -> Result<()> {
    loop {
        queue.flush()?;
        queue.dispatch_pending(state)?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let socket = connection.as_fd();
        let mut ready = [
            PollFd::new(&socket, PollFlags::IN),
            PollFd::new(stop, PollFlags::IN),
        ];
        match poll(&mut ready, None) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
        if !ready[1].revents().is_empty() {
            return Ok(());
        }
        guard.read()?;
    }
}

struct State {
    events: UnboundedSender<ShortcutEvent>,
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &wayland_client::Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
wayland_client::delegate_noop!(State: HyprlandGlobalShortcutsManagerV1);

impl Dispatch<HyprlandGlobalShortcutV1, SharedString> for State {
    fn event(
        state: &mut Self,
        _: &HyprlandGlobalShortcutV1,
        event: Event,
        id: &SharedString,
        _: &wayland_client::Connection,
        _: &QueueHandle<Self>,
    ) {
        let event = match event {
            Event::Pressed { .. } => ShortcutEvent::Pressed(id.clone()),
            Event::Released { .. } => ShortcutEvent::Released(id.clone()),
        };
        let _ = state.events.unbounded_send(event);
    }
}
