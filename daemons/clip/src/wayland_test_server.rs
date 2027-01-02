//! An isolated wlr data-control compositor over socket pairs, never the
//! desktop's: it offers selections to capture and records published sources. With `owned` it
//! also passes the selection from one program to the next, as a real one does.
use std::{
    collections::HashMap,
    fs::File,
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use wayland_protocols_wlr::data_control::v1::server::{
    zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1 as manager,
    zwlr_data_control_offer_v1 as offer, zwlr_data_control_source_v1 as source,
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, ListeningSocket, New,
    Resource, backend::ObjectId, protocol::wl_seat,
};

pub(crate) type Representation = (&'static str, &'static [u8]);
/// Who has the bytes of a selection: the compositor itself, in the place of a program that is
/// not the daemon, or the client that set it.
#[derive(Clone)]
pub(crate) enum Content {
    Here(Vec<Representation>),
    Client(source::ZwlrDataControlSourceV1),
}
/// Set to the socket of this compositor in a process that has no other one.
pub(crate) const ONLY_ONE: &str = "CLIP_TEST_COMPOSITOR";
/// Whether whatever this process does to the clipboard ends in this compositor.
pub(crate) fn is_the_only_one() -> bool {
    std::env::var_os(ONLY_ONE).is_some_and(|it| std::env::var_os("WAYLAND_DISPLAY") == Some(it))
}
pub(crate) const BOOTSTRAP: &[Representation] = &[("text/plain", b"boot")];

#[derive(Default)]
pub(crate) struct Server {
    /// Offer `BOOTSTRAP` as the selection when a client gets its device.
    pub bootstrap: bool,
    pub device: Option<device::ZwlrDataControlDeviceV1>,
    /// MIME types clients received from offers.
    pub requested: Vec<String>,
    pub destroyed: usize,
    /// Keep receive pipes open, unwritten, instead of sending the bytes.
    pub stall: bool,
    pub stalled: Option<File>,
    /// Sources clients set as the selection, and the MIME types they offered.
    pub sources: Vec<source::ZwlrDataControlSourceV1>,
    pub offers: Vec<String>,
    /// `set_selection(None)` requests.
    pub clears: usize,
    /// Pass the selection on, and to every device.
    pub owned: bool,
    /// Take no notice of `set_selection(None)`.
    pub stubborn: bool,
    /// Take this long for `set_selection(None)`.
    pub slow: Duration,
    /// Take this long for everybody who connects, as whoever copies something does first.
    pub slow_to_meet: Duration,
    /// What a clipboard manager puts on the clipboard as soon as it is empty.
    pub restored: Option<&'static [Representation]>,
    /// What the second seat has, and keeps whatever it is asked.
    pub second: Option<&'static [Representation]>,
    pub current: Option<Content>,
    pub devices: Vec<device::ZwlrDataControlDeviceV1>,
    pub offered: HashMap<ObjectId, Vec<String>>,
}

impl Server {
    pub fn offer(&self, handle: &DisplayHandle, payload: &[Representation], primary: bool) {
        let device = self.device.as_ref().unwrap();
        let resource = self.announce(handle, device, Content::Here(payload.to_vec()));
        if primary {
            device.primary_selection(Some(&resource));
        } else {
            device.selection(Some(&resource));
        }
    }

    fn announce(
        &self,
        handle: &DisplayHandle,
        device: &device::ZwlrDataControlDeviceV1,
        content: Content,
    ) -> offer::ZwlrDataControlOfferV1 {
        let mimes = self.mimes(&content);
        let resource = device
            .client()
            .unwrap()
            .create_resource::<offer::ZwlrDataControlOfferV1, _, Self>(handle, 1, content)
            .unwrap();
        device.data_offer(&resource);
        for mime in mimes {
            resource.offer(mime);
        }
        resource
    }

    fn mimes(&self, content: &Content) -> Vec<String> {
        match content {
            Content::Here(payload) => payload.iter().map(|(mime, _)| (*mime).into()).collect(),
            Content::Client(source) => self.offered.get(&source.id()).cloned().unwrap_or_default(),
        }
    }

    /// The selection has a new owner, or none. The one before is told, and so is every device.
    pub fn own(&mut self, handle: &DisplayHandle, content: Option<Content>) {
        if let Some(Content::Client(source)) = std::mem::replace(&mut self.current, content) {
            source.cancelled();
        }
        self.devices.retain(Resource::is_alive);
        for device in self.devices.iter().filter(|it| seat_of(it) == 0) {
            self.tell(handle, device);
        }
    }

    fn tell(&self, handle: &DisplayHandle, device: &device::ZwlrDataControlDeviceV1) {
        let there = match seat_of(device) {
            0 => self.there(),
            _ => self.second.map(|it| Content::Here(it.to_vec())),
        };
        let offer = there.map(|content| self.announce(handle, device, content));
        device.selection(offer.as_ref());
    }

    /// What can be pasted. The content of a client goes with the client.
    fn there(&self) -> Option<Content> {
        self.current.clone().filter(|content| match content {
            Content::Here(_) => true,
            Content::Client(source) => source.is_alive(),
        })
    }

    /// The MIME types of what can be pasted.
    pub fn pastable(&self) -> Option<Vec<String>> {
        self.there().map(|content| self.mimes(&content))
    }
}

/// Which seat a device is for: 0 or 1.
fn seat_of(device: &device::ZwlrDataControlDeviceV1) -> usize {
    *device.data().unwrap()
}

/// This compositor on a socket of its own, for whole programs and more than one client. It
/// has a second seat, which stays empty unless somebody fills it.
pub(crate) struct Listening {
    socket: PathBuf,
    pub state: Arc<Mutex<Server>>,
    handle: DisplayHandle,
    stopped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Listening {
    pub fn on(socket: PathBuf) -> Self {
        let path = socket.clone();
        let socket = ListeningSocket::bind_absolute(socket).unwrap();
        let mut display = display();
        let handle = display.handle();
        handle.create_global::<Server, wl_seat::WlSeat, usize>(7, 1);
        let state = Arc::new(Mutex::new(Server {
            owned: true,
            ..Server::default()
        }));
        let stopped = Arc::new(AtomicBool::new(false));
        let (served, stop) = (state.clone(), stopped.clone());
        let thread = std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                while let Some(client) = socket.accept().unwrap() {
                    display
                        .handle()
                        .insert_client(client, Arc::new(()))
                        .unwrap();
                }
                display
                    .dispatch_clients(&mut *served.lock().unwrap())
                    .unwrap();
                display.flush_clients().unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        Self {
            socket: path,
            state,
            handle,
            stopped,
            thread: Some(thread),
        }
    }

    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }

    /// Another program copies something.
    pub fn copy(&self, payload: &[Representation]) {
        let content = Content::Here(payload.to_vec());
        self.state.lock().unwrap().own(&self.handle, Some(content));
    }

    pub fn pastable(&self) -> Option<Vec<String>> {
        self.state.lock().unwrap().pastable()
    }
}
impl Drop for Listening {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A display advertising data-control and one seat.
pub(crate) fn display() -> Display<Server> {
    let display = Display::<Server>::new().unwrap();
    let handle = display.handle();
    handle.create_global::<Server, manager::ZwlrDataControlManagerV1, _>(2, ());
    handle.create_global::<Server, wl_seat::WlSeat, usize>(7, 0);
    display
}

/// Connect a new client; returns the server end of its socket and the client.
pub(crate) fn connect(display: &Display<Server>) -> (UnixStream, wayland_client::Connection) {
    let (server, client) = UnixStream::pair().unwrap();
    let socket = server.try_clone().unwrap();
    display
        .handle()
        .insert_client(server, Arc::new(()))
        .unwrap();
    (
        socket,
        wayland_client::Connection::from_socket(client).unwrap(),
    )
}

macro_rules! bind_with_unit_data {
    ($($interface:ty),*) => {$(
        impl GlobalDispatch<$interface, ()> for Server {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                _: &(),
                data: &mut DataInit<'_, Self>,
            ) {
                data.init(resource, ());
            }
        }
    )*};
}
bind_with_unit_data!(manager::ZwlrDataControlManagerV1);

impl GlobalDispatch<wl_seat::WlSeat, usize> for Server {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_seat::WlSeat>,
        seat: &usize,
        data: &mut DataInit<'_, Self>,
    ) {
        if *seat == 0 {
            std::thread::sleep(state.slow_to_meet);
        }
        data.init(resource, *seat);
    }
}
impl Dispatch<wl_seat::WlSeat, usize> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_seat::WlSeat,
        _: wl_seat::Request,
        _: &usize,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
impl Dispatch<manager::ZwlrDataControlManagerV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &manager::ZwlrDataControlManagerV1,
        request: manager::Request,
        _: &(),
        handle: &DisplayHandle,
        data: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::CreateDataSource { id } => {
                data.init(id, ());
            }
            manager::Request::GetDataDevice { id, seat } => {
                let device = data.init(id, *seat.data::<usize>().unwrap());
                if state.owned {
                    state.tell(handle, &device);
                    state.devices.push(device.clone());
                }
                state.device = Some(device);
                if state.bootstrap {
                    state.offer(handle, BOOTSTRAP, false);
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<device::ZwlrDataControlDeviceV1, usize> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &device::ZwlrDataControlDeviceV1,
        request: device::Request,
        seat: &usize,
        handle: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let device::Request::SetSelection { source } = request {
            if source.is_none() {
                std::thread::sleep(state.slow);
            }
            if state.owned && *seat == 0 && (source.is_some() || !state.stubborn) {
                state.own(handle, source.clone().map(Content::Client));
                if let (None, Some(restored)) = (&source, state.restored) {
                    state.own(handle, Some(Content::Here(restored.to_vec())));
                }
            }
            match source {
                Some(source) => state.sources.push(source),
                None => state.clears += 1,
            }
        }
    }
}
impl Dispatch<source::ZwlrDataControlSourceV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        source: &source::ZwlrDataControlSourceV1,
        request: source::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let source::Request::Offer { mime_type } = request {
            state.offers.push(mime_type.clone());
            state
                .offered
                .entry(source.id())
                .or_default()
                .push(mime_type);
        }
    }
}
impl Dispatch<offer::ZwlrDataControlOfferV1, Content> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &offer::ZwlrDataControlOfferV1,
        request: offer::Request,
        content: &Content,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            offer::Request::Receive { mime_type, fd } => {
                let payload = match content {
                    Content::Here(payload) => payload,
                    Content::Client(source) => {
                        if source.is_alive() {
                            source.send(mime_type, fd.as_fd());
                        }
                        return;
                    }
                };
                let bytes = payload
                    .iter()
                    .find(|(mime, _)| *mime == mime_type)
                    .unwrap()
                    .1;
                state.requested.push(mime_type);
                let mut file = File::from(fd);
                if state.stall {
                    state.stalled = Some(file);
                } else {
                    // Who asked may have stopped meanwhile.
                    let _ = file.write_all(bytes);
                }
            }
            offer::Request::Destroy => state.destroyed += 1,
            _ => {}
        }
    }
}
