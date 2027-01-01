//! Takes the selection from whoever has it, on every seat, and looks what came of that.
//!
//! The protocol has no answer to a request. So this asks for the state of every seat first,
//! which also proves that the compositor answers at all: one that does not is never asked to
//! clear anything, or it would do so later, when something else has been copied.
use std::{
    fmt,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    protocol::{wl_callback, wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ed, ext_data_control_manager_v1 as em,
    ext_data_control_offer_v1 as eo,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wd, zwlr_data_control_manager_v1 as wm,
    zwlr_data_control_offer_v1 as wo,
};

/// For the whole way, so that a compositor that does not answer does not keep the caller.
const PATIENCE: Duration = Duration::from_secs(3);
/// For a compositor that answers before it has told of the change.
const SETTLING: Duration = Duration::from_millis(500);

/// Why there is, or may be, something on the clipboard. Each is a whole sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uncleared {
    /// Nothing was asked of the compositor.
    Unreached(String),
    /// It was asked, and did not answer in time.
    Unanswered,
    /// What was there before is there still.
    Kept(Seats),
    /// It was empty, and is not any more.
    Refilled(Seats),
}

/// So many of all seats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seats {
    these: usize,
    all: usize,
}

impl fmt::Display for Seats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.all {
            1 => Ok(()),
            all => write!(f, " of {} of {all} seats", self.these),
        }
    }
}

impl fmt::Display for Uncleared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreached(why) => write!(
                f,
                "The clipboard could not be cleared, so what was copied last can still be pasted: {why}"
            ),
            Self::Unanswered => f.write_str(
                "The compositor did not say in time whether it has cleared the clipboard; if it \
                 does so later, that takes what is copied until then",
            ),
            Self::Kept(seats) => write!(
                f,
                "The compositor did not clear the clipboard{seats}, so what was copied last can still be pasted"
            ),
            Self::Refilled(seats) => write!(
                f,
                "The clipboard{seats} was cleared, but another program has put something on it again"
            ),
        }
    }
}

fn unreached(why: impl ToString) -> Uncleared {
    Uncleared::Unreached(why.to_string())
}

/// Once it was asked, nobody knows what becomes of it if it is silent from then on.
fn lost(asked: bool, why: impl ToString) -> Uncleared {
    match asked {
        true => Uncleared::Unanswered,
        false => unreached(why),
    }
}

pub(super) fn clear() -> Result<(), Uncleared> {
    clear_on(Connection::connect_to_env().map_err(unreached)?, PATIENCE)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The compositor has named what it has.
    Named,
    /// It has told what is on every seat.
    Seen,
    /// It has taken the request.
    Asked,
}

#[derive(Default)]
struct Seat {
    filled: bool,
    /// Since it was asked to clear it.
    emptied: bool,
}

enum Device {
    Ext(ed::ExtDataControlDeviceV1),
    Wlr(wd::ZwlrDataControlDeviceV1),
}

struct State {
    registry: wl_registry::WlRegistry,
    named: Vec<wl_seat::WlSeat>,
    ext: Option<u32>,
    wlr: Option<u32>,
    devices: Vec<Device>,
    seats: Vec<Seat>,
    step: Option<Step>,
    unable: bool,
}

fn clear_on(connection: Connection, patience: Duration) -> Result<(), Uncleared> {
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    let mut state = State {
        registry: connection.display().get_registry(&qh, ()),
        named: vec![],
        ext: None,
        wlr: None,
        devices: vec![],
        seats: vec![],
        step: None,
        unable: false,
    };
    connection.display().sync(&qh, Step::Named);
    let end = Instant::now() + patience;
    let mut asked = false;
    let mut settled = None;
    loop {
        queue
            .dispatch_pending(&mut state)
            .map_err(|error| lost(asked, error))?;
        if state.unable {
            return Err(unreached("it has no data-control protocol"));
        }
        let now = Instant::now();
        let mut until = end;
        if state.step == Some(Step::Seen) && !asked {
            if state.devices.is_empty() {
                return Ok(());
            }
            for device in &state.devices {
                match device {
                    Device::Ext(device) => device.set_selection(None),
                    Device::Wlr(device) => device.set_selection(None),
                }
            }
            connection.display().sync(&qh, Step::Asked);
            asked = true;
        } else if state.step == Some(Step::Asked) {
            let settled = *settled.get_or_insert((now + SETTLING).min(end));
            if state.seats.iter().all(|it| it.emptied || !it.filled) || now >= settled {
                return state.found();
            }
            until = settled;
        }
        if now >= end {
            return Err(lost(asked, "the compositor does not answer"));
        }
        let wait = until.saturating_duration_since(now);
        crate::wayland_io::read_events::<_, 1>(&connection, &mut queue, [], Some(wait))
            .map_err(|error| lost(asked, error))?;
    }
}

impl State {
    fn watch(&mut self, connection: &Connection, qh: &QueueHandle<Self>) {
        macro_rules! devices {
            ($manager:ty, $name:expr, $device:expr) => {{
                let manager: $manager = self.registry.bind($name, 1, qh, ());
                for (n, seat) in self.named.iter().enumerate() {
                    self.devices
                        .push($device(manager.get_data_device(seat, qh, n)));
                    self.seats.push(Seat::default());
                }
            }};
        }
        match (self.ext, self.wlr) {
            (Some(name), _) => devices!(em::ExtDataControlManagerV1, name, Device::Ext),
            (None, Some(name)) => devices!(wm::ZwlrDataControlManagerV1, name, Device::Wlr),
            (None, None) => self.unable = true,
        }
        connection.display().sync(qh, Step::Seen);
    }

    fn selection(&mut self, seat: usize, filled: bool) {
        let asked = matches!(self.step, Some(Step::Seen | Step::Asked));
        if let Some(seat) = self.seats.get_mut(seat) {
            seat.filled = filled;
            seat.emptied |= asked && !filled;
        }
    }

    fn found(&self) -> Result<(), Uncleared> {
        let count = |emptied| {
            let filled = self.seats.iter().filter(|it| it.filled);
            Seats {
                these: filled.filter(|it| it.emptied == emptied).count(),
                all: self.seats.len(),
            }
        };
        match (count(false), count(true)) {
            (kept, _) if kept.these > 0 => Err(Uncleared::Kept(kept)),
            (_, refilled) if refilled.these > 0 => Err(Uncleared::Refilled(refilled)),
            _ => Ok(()),
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "ext_data_control_manager_v1" => state.ext = Some(name),
                "zwlr_data_control_manager_v1" => state.wlr = Some(name),
                "wl_seat" => state.named.push(state.registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<wl_callback::WlCallback, Step> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        step: &Step,
        connection: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        state.step = Some(*step);
        if *step == Step::Named {
            state.watch(connection, qh);
        }
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore em::ExtDataControlManagerV1);
delegate_noop!(State: ignore wm::ZwlrDataControlManagerV1);
macro_rules! device {
    ($device:ident, $dt:ident, $offer:ident, $ot:ident) => {
        impl Dispatch<$device::$dt, usize> for State {
            fn event(
                state: &mut Self,
                _: &$device::$dt,
                event: $device::Event,
                seat: &usize,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    $device::Event::DataOffer { id } => id.destroy(),
                    $device::Event::Selection { id } => state.selection(*seat, id.is_some()),
                    // The seat is gone, and what was on it.
                    $device::Event::Finished => state.selection(*seat, false),
                    _ => {}
                }
            }
            event_created_child!(State, $device::$dt, [0 => ($offer::$ot, ())]);
        }
        delegate_noop!(State: ignore $offer::$ot);
    };
}
device!(ed, ExtDataControlDeviceV1, eo, ExtDataControlOfferV1);
device!(wd, ZwlrDataControlDeviceV1, wo, ZwlrDataControlOfferV1);

#[cfg(test)]
#[path = "clear_tests.rs"]
mod tests;
