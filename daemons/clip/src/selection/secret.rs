//! Memory-only data-control source. Expiry drops *this connection*, never clears
//! the seat selection, so a newer owner cannot be erased by an old timer.
use rustix::fs::{OFlags, fcntl_setfl};
use shelllist_daemon_core::socket::Secret;
use std::{
    fs::File,
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    protocol::{wl_callback, wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ed, ext_data_control_manager_v1 as em,
    ext_data_control_offer_v1 as eo, ext_data_control_source_v1 as es,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wd, zwlr_data_control_manager_v1 as wm,
    zwlr_data_control_offer_v1 as wo, zwlr_data_control_source_v1 as ws,
};

const MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "x-kde-passwordManagerHint",
    "application/x-shelllist-sensitive",
];
pub(super) static OWNERS: AtomicUsize = AtomicUsize::new(0);
struct Admission;
impl Drop for Admission {
    fn drop(&mut self) {
        OWNERS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) fn publish(text: Secret<String>, seconds: u16) -> Result<(), String> {
    super::validate_sensitive(&text, seconds)?;
    OWNERS
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < 16).then_some(n + 1)
        })
        .map_err(|_| "Too many sensitive clipboard owners")?;
    let admission = Admission;
    let (send, recv) = mpsc::sync_channel(1);
    // If the caller times out, the worker must not publish later.
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = cancelled.clone();
    std::thread::Builder::new()
        .name("secret-selection".into())
        .spawn(move || {
            let _admission = admission;
            if let Err(error) = run(text, seconds, &send, &cancel) {
                let _ = send.try_send(Err(error));
            }
        })
        .map_err(|_| "Cannot start sensitive clipboard owner")?;
    let result = recv
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "Sensitive clipboard ownership was not acknowledged".to_string())
        .and_then(|v| v);
    if result.is_err() {
        cancelled.store(true, Ordering::SeqCst);
    }
    result
}

#[derive(Clone, Copy)]
enum Barrier {
    Registry,
    Owned,
}
struct State {
    registry: wl_registry::WlRegistry,
    seats: Vec<wl_seat::WlSeat>,
    ext: Option<u32>,
    wlr: Option<u32>,
    text: Secret<String>,
    owners: usize,
    owned: bool,
    error: Option<&'static str>,
}
impl State {
    fn initialize(&mut self, connection: &Connection, qh: &QueueHandle<Self>) {
        if self.seats.is_empty() {
            self.error = Some("No Wayland seat");
            return;
        }
        // Both protocol families have the same shape but distinct types.
        macro_rules! own_seats {
            ($manager:ty, $name:expr, $version:expr) => {{
                let manager: $manager = self.registry.bind($name, $version, qh, ());
                for seat in &self.seats {
                    let source = manager.create_data_source(qh, ());
                    for mime in MIMES {
                        source.offer((*mime).into());
                    }
                    manager
                        .get_data_device(seat, qh, ())
                        .set_selection(Some(&source));
                    self.owners += 1;
                }
            }};
        }
        match (self.ext, self.wlr) {
            (Some(name), _) => own_seats!(em::ExtDataControlManagerV1, name, 1),
            (None, Some(name)) => own_seats!(wm::ZwlrDataControlManagerV1, name, 2),
            (None, None) => {
                self.error = Some("Sensitive clipboard requires Wayland data-control");
                return;
            }
        }
        connection.display().sync(qh, Barrier::Owned);
    }
    /// Ends the owner: a protocol error, or every owned source was cancelled.
    fn outcome(&self) -> Option<Result<(), String>> {
        if let Some(error) = self.error {
            return Some(Err(error.into()));
        }
        (self.owned && self.owners == 0).then_some(Ok(()))
    }
    fn send(&self, mime: &str, fd: std::os::fd::OwnedFd) {
        let mut file = File::from(fd);
        // Never block the expiry loop on a stalled/malicious paste client.
        if fcntl_setfl(&file, OFlags::NONBLOCK).is_err() {
            return;
        }
        let data: &[u8] = match mime {
            "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" => {
                self.text.reveal_secret().as_bytes()
            }
            "x-kde-passwordManagerHint" => b"secret",
            "application/x-shelllist-sensitive" => b"1",
            _ => return,
        };
        let _ = file.write_all(data);
    }
}
fn run(
    text: Secret<String>,
    seconds: u16,
    ack: &mpsc::SyncSender<Result<(), String>>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|_| "Wayland connection unavailable")?;
    run_on(
        connection,
        text,
        (seconds > 0).then(|| Duration::from_secs(u64::from(seconds))),
        ack,
        cancel,
    )
}
fn run_on(
    connection: Connection,
    text: Secret<String>,
    expiry: Option<Duration>,
    ack: &mpsc::SyncSender<Result<(), String>>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    let mut state = State {
        registry: connection.display().get_registry(&qh, ()),
        seats: vec![],
        ext: None,
        wlr: None,
        text,
        owners: 0,
        owned: false,
        error: None,
    };
    connection.display().sync(&qh, Barrier::Registry);
    let started = Instant::now();
    // Once ownership is acknowledged: when it expires, if ever.
    let mut acknowledged: Option<Option<Instant>> = None;
    loop {
        let expired = acknowledged
            .flatten()
            .is_some_and(|until| Instant::now() >= until);
        if cancel.load(Ordering::SeqCst) || expired {
            return Ok(());
        }
        if !state.owned && started.elapsed() > Duration::from_secs(2) {
            return Err("Sensitive clipboard initialization timed out".into());
        }
        queue
            .dispatch_pending(&mut state)
            .map_err(|_| "Sensitive clipboard dispatch failed")?;
        if let Some(result) = state.outcome() {
            return result;
        }
        if state.owned && acknowledged.is_none() {
            let deadline = expiry.map(|duration| Instant::now() + duration);
            ack.send(Ok(()))
                .map_err(|_| "Sensitive clipboard caller disappeared")?;
            acknowledged = Some(deadline);
        }
        // Until acknowledged, tick so caller cancellation and the startup timeout
        // are observed. Afterwards only Wayland traffic or expiry can end ownership.
        let timeout = match acknowledged {
            Some(deadline) => deadline.map(|until| until.saturating_duration_since(Instant::now())),
            None => Some(Duration::from_millis(25)),
        };
        crate::wayland_io::read_events::<_, 1>(&connection, &mut queue, [], timeout)?;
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
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "ext_data_control_manager_v1" => state.ext = Some(name),
                "zwlr_data_control_manager_v1" if version >= 2 => state.wlr = Some(name),
                "wl_seat" if state.seats.len() < 16 => {
                    state
                        .seats
                        .push(state.registry.bind(name, version.min(7), qh, ()))
                }
                _ => {}
            }
        }
    }
}
impl Dispatch<wl_callback::WlCallback, Barrier> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        barrier: &Barrier,
        connection: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match barrier {
            Barrier::Registry => state.initialize(connection, qh),
            Barrier::Owned => state.owned = true,
        }
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore em::ExtDataControlManagerV1);
delegate_noop!(State: ignore wm::ZwlrDataControlManagerV1);
macro_rules! protocol {
    ($device:ident, $dt:ident, $source:ident, $st:ident, $offer:ident, $ot:ident) => {
        impl Dispatch<$source::$st, ()> for State {
            fn event(state: &mut Self, source: &$source::$st, event: $source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $source::Event::Send { mime_type, fd } => state.send(&mime_type, fd),
                    $source::Event::Cancelled => { source.destroy(); state.owners = state.owners.saturating_sub(1); }
                    _ => {}
                }
            }
        }
        impl Dispatch<$device::$dt, ()> for State {
            fn event(state: &mut Self, _: &$device::$dt, event: $device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                match event {
                    $device::Event::DataOffer { id } => id.destroy(),
                    $device::Event::Finished => state.error = Some("Sensitive clipboard device disappeared"),
                    _ => {}
                }
            }
            event_created_child!(State, $device::$dt, [0 => ($offer::$ot, ())]);
        }
        delegate_noop!(State: ignore $offer::$ot);
    };
}
protocol!(
    ed,
    ExtDataControlDeviceV1,
    es,
    ExtDataControlSourceV1,
    eo,
    ExtDataControlOfferV1
);
protocol!(
    wd,
    ZwlrDataControlDeviceV1,
    ws,
    ZwlrDataControlSourceV1,
    wo,
    ZwlrDataControlOfferV1
);

#[cfg(test)]
#[path = "secret_tests.rs"]
mod protocol_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn sensitive_markers_are_always_offered_and_invalid_requests_never_open_wayland() {
        assert!(super::MIMES.contains(&"x-kde-passwordManagerHint"));
        assert!(super::MIMES.contains(&"application/x-shelllist-sensitive"));
        for (text, seconds) in [
            ("", 0),
            (&*"1".repeat(257), 0),
            ("123456", 301),
            ("123456", 9),
        ] {
            let text = super::Secret::new(text.to_owned());
            assert!(super::publish(text, seconds).is_err());
        }
        assert_eq!(super::OWNERS.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}
