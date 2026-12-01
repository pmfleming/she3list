//! An isolated wlr data-control compositor over socket pairs, never the
//! desktop's: it offers selections to capture and records published sources.
use std::{fs::File, io::Write, os::unix::net::UnixStream, sync::Arc};
use wayland_protocols_wlr::data_control::v1::server::{
    zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1 as manager,
    zwlr_data_control_offer_v1 as offer, zwlr_data_control_source_v1 as source,
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
    protocol::wl_seat,
};

pub(crate) type Representation = (&'static str, &'static [u8]);
type Payload = Vec<Representation>;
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
}

impl Server {
    pub fn offer(&self, handle: &DisplayHandle, payload: &[Representation], primary: bool) {
        let device = self.device.as_ref().unwrap();
        let resource = device
            .client()
            .unwrap()
            .create_resource::<offer::ZwlrDataControlOfferV1, _, Self>(handle, 1, payload.to_vec())
            .unwrap();
        device.data_offer(&resource);
        for (mime, _) in payload {
            resource.offer((*mime).into());
        }
        if primary {
            device.primary_selection(Some(&resource));
        } else {
            device.selection(Some(&resource));
        }
    }
}

/// A display advertising data-control and one seat.
pub(crate) fn display() -> Display<Server> {
    let display = Display::<Server>::new().unwrap();
    let handle = display.handle();
    handle.create_global::<Server, manager::ZwlrDataControlManagerV1, _>(2, ());
    handle.create_global::<Server, wl_seat::WlSeat, _>(7, ());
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
bind_with_unit_data!(manager::ZwlrDataControlManagerV1, wl_seat::WlSeat);

impl Dispatch<wl_seat::WlSeat, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_seat::WlSeat,
        _: wl_seat::Request,
        _: &(),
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
            manager::Request::GetDataDevice { id, .. } => {
                state.device = Some(data.init(id, ()));
                if state.bootstrap {
                    state.offer(handle, BOOTSTRAP, false);
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<device::ZwlrDataControlDeviceV1, ()> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &device::ZwlrDataControlDeviceV1,
        request: device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let device::Request::SetSelection { source } = request {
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
        _: &source::ZwlrDataControlSourceV1,
        request: source::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let source::Request::Offer { mime_type } = request {
            state.offers.push(mime_type);
        }
    }
}
impl Dispatch<offer::ZwlrDataControlOfferV1, Payload> for Server {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &offer::ZwlrDataControlOfferV1,
        request: offer::Request,
        payload: &Payload,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            offer::Request::Receive { mime_type, fd } => {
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
                    file.write_all(bytes).unwrap();
                }
            }
            offer::Request::Destroy => state.destroyed += 1,
            _ => {}
        }
    }
}
