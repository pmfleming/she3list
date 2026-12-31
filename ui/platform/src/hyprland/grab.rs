//! The focus grab: `hyprland_focus_grab_v1` on GPUI's own connection.
//!
//! While a grab is active, the windows in it get all input. A press anywhere else
//! ends it, and Hyprland says so. GPUI 0.3 has nothing like it for layer-shell
//! windows; the canary `no_focus_grab` fails when it does. Then this file and
//! `foreign.rs` can go, and [`crate::panel`] uses GPUI's own.

use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result};
use futures::channel::oneshot;
use gpui::{App, Global, Window};
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

use super::focus_grab_v1::hyprland_focus_grab_manager_v1::HyprlandFocusGrabManagerV1;
use super::focus_grab_v1::hyprland_focus_grab_v1::{Event, HyprlandFocusGrabV1};
use super::foreign;
use crate::safety::KeyboardPermit;

/// Our queue on GPUI's display. Made with the first grab, gone after
/// [`shut_down`].
struct Queue {
    connection: Connection,
    handle: QueueHandle<State>,
    manager: HyprlandFocusGrabManagerV1,
    stop: OwnedFd,
    thread: JoinHandle<()>,
}

/// `None` once the application is quitting. A grab that outlives the queue finds
/// nothing here and leaves the closed display alone.
type Shared = Arc<Mutex<Option<Queue>>>;

struct Grabs(Shared);
impl Global for Grabs {}

/// An active grab. Dropping it gives the input back.
pub(crate) struct Grab {
    proxy: HyprlandFocusGrabV1,
    shared: Shared,
}

/// Resolves when a press outside ended the grab; fails when the grab was dropped
/// first.
pub(crate) type Ended = oneshot::Receiver<()>;

impl Grab {
    /// Starts a grab with no windows. Nothing happens before the first
    /// [`Grab::add`].
    pub(crate) fn begin(_: KeyboardPermit, window: &Window, cx: &mut App) -> Result<(Self, Ended)> {
        let shared = match cx.try_global::<Grabs>() {
            Some(grabs) => grabs.0.clone(),
            None => {
                let shared: Shared = Arc::new(Mutex::new(Some(Queue::start(window)?)));
                cx.set_global(Grabs(shared.clone()));
                shared
            }
        };
        let (sender, ended) = oneshot::channel();
        let proxy = {
            let queue = shared.lock().unwrap_or_else(PoisonError::into_inner);
            let queue = queue.as_ref().context("the application is quitting")?;
            let ending = Mutex::new(Some(sender));
            queue.manager.create_grab(&queue.handle, ending)
        };
        Ok((Self { proxy, shared }, ended))
    }

    /// Adds a window, which must be on the screen already.
    ///
    /// Hyprland gives the keyboard to some window of the first commit, in no
    /// fixed order. So each window gets a commit of its own: the first one added
    /// gets the keyboard, the others only accept the pointer.
    pub(crate) fn add(&self, window: &Window) -> Result<()> {
        let queue = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        let queue = queue.as_ref().context("the application is quitting")?;
        let surface = foreign::surface(&queue.connection, window)?;
        self.proxy.add_surface(&surface);
        self.proxy.commit();
        queue.connection.flush()?;
        Ok(())
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        let queue = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(queue) = queue.as_ref() {
            self.proxy.destroy();
            let _ = queue.connection.flush();
        }
    }
}

/// Whether the compositor of this window can grab the focus.
pub fn is_supported(window: &Window) -> bool {
    let check = || -> Result<()> {
        let connection = foreign::connection(window)?;
        let (globals, queue) = registry_queue_init::<State>(&connection)?;
        globals.bind::<HyprlandFocusGrabManagerV1, _, _>(&queue.handle(), 1..=1, ())?;
        Ok(())
    };
    check().is_ok()
}

/// Ends our use of GPUI's display. Must run before GPUI closes it.
pub(crate) fn shut_down(cx: &mut App) {
    let Some(grabs) = cx.try_global::<Grabs>() else {
        return;
    };
    let mut shared = grabs.0.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(queue) = shared.take() {
        queue.manager.destroy();
        let _ = queue.connection.flush();
        let _ = rustix::io::write(&queue.stop, &1u64.to_ne_bytes());
        let _ = queue.thread.join();
    }
}

impl Queue {
    fn start(window: &Window) -> Result<Self> {
        let connection = foreign::connection(window)?;
        let (globals, events) = registry_queue_init::<State>(&connection)?;
        let handle = events.handle();
        let manager = globals
            .bind(&handle, 1..=1, ())
            .context("this compositor has no hyprland_focus_grab_manager_v1")?;
        let stop = eventfd(0, EventfdFlags::CLOEXEC)?;
        let stopped = stop.try_clone()?;
        let thread = std::thread::Builder::new()
            .name("focus-grab".into())
            .spawn({
                let connection = connection.clone();
                move || {
                    if let Err(error) = pump(&connection, events, &stopped) {
                        log::error!("focus grabs have stopped working: {error:#}");
                    }
                }
            })?;
        Ok(Self {
            connection,
            handle,
            manager,
            stop,
            thread,
        })
    }
}

/// Reads our events until `stop` becomes readable. libwayland lets several
/// threads read one display as long as each prepares first, which
/// `prepare_read` does.
fn pump(connection: &Connection, mut events: EventQueue<State>, stop: &OwnedFd) -> Result<()> {
    loop {
        events.dispatch_pending(&mut State)?;
        let Some(guard) = events.prepare_read() else {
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
        let socket = ready[0].revents();
        if socket.contains(PollFlags::IN) {
            // Fails with "would block" when GPUI's thread read first.
            let _ = guard.read();
        } else if socket.intersects(PollFlags::HUP | PollFlags::ERR) {
            anyhow::bail!("the compositor closed the connection");
        }
    }
}

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
wayland_client::delegate_noop!(State: HyprlandFocusGrabManagerV1);

impl Dispatch<HyprlandFocusGrabV1, Mutex<Option<oneshot::Sender<()>>>> for State {
    fn event(
        _: &mut Self,
        _: &HyprlandFocusGrabV1,
        Event::Cleared: Event,
        ending: &Mutex<Option<oneshot::Sender<()>>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sender = ending.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(sender) = sender {
            let _ = sender.send(());
        }
    }
}
