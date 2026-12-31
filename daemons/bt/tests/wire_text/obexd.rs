//! A made-up obexd: it takes files and offers some, and nothing leaves the process.
use std::{collections::HashMap, sync::Mutex};
use zbus::{
    Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, object_server::SignalEmitter,
};

use super::test_bus::Bus;

const ROOT: &str = "/org/bluez/obex";
const SESSION: &str = "/org/bluez/obex/session0";

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.obex.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
}

struct Obexd {
    transfers: u32,
}

#[zbus::interface(name = "org.bluez.obex.Client1")]
impl Obexd {
    fn create_session(
        &self,
        destination: &str,
        _args: HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, Error> {
        if destination.ends_with("04") {
            return Err(Error::Failed("made up".into()));
        }
        Ok(SESSION.try_into().unwrap())
    }
    fn remove_session(&self, _session: OwnedObjectPath) {}
}

struct AgentManager;

#[zbus::interface(name = "org.bluez.obex.AgentManager1")]
impl AgentManager {
    fn register_agent(&self, _path: OwnedObjectPath) {}
}

struct Session;

#[zbus::interface(name = "org.bluez.obex.Session1")]
impl Session {
    #[zbus(property)]
    fn source(&self) -> &str {
        "02:00:00:00:00:A0"
    }
    #[zbus(property)]
    fn destination(&self) -> &str {
        "02:00:00:00:00:01"
    }
}

struct Push;

#[zbus::interface(name = "org.bluez.obex.ObjectPush1")]
impl Push {
    async fn send_file(
        &self,
        _path: &str,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> Result<(OwnedObjectPath, HashMap<String, OwnedVariant>), Error> {
        let obexd = server.interface::<_, Obexd>(ROOT).await?;
        let number = {
            let mut obexd = obexd.get_mut().await;
            obexd.transfers += 1;
            obexd.transfers
        };
        let path = transfer(number);
        server.at(path.as_str(), Transfer::new(1000)).await?;
        let status = OwnedVariant::try_from(Variant::from("queued")).unwrap();
        let properties = [("Status", status), ("Size", OwnedVariant::from(1000_u64))];
        Ok((
            path.try_into().unwrap(),
            properties.map(|(name, value)| (name.into(), value)).into(),
        ))
    }
}

/// The path of a transfer. Those that a device offers have a number above a hundred.
pub fn transfer(number: u32) -> String {
    format!("{SESSION}/transfer{number}")
}

pub struct Transfer {
    size: u64,
    now: Mutex<(String, u64)>,
}

impl Transfer {
    pub fn new(size: u64) -> Self {
        Self {
            size,
            now: Mutex::new(("queued".into(), 0)),
        }
    }
}

#[zbus::interface(name = "org.bluez.obex.Transfer1")]
impl Transfer {
    fn cancel(&self) {}
    #[zbus(property)]
    fn status(&self) -> String {
        self.now.lock().unwrap().0.clone()
    }
    #[zbus(property)]
    fn transferred(&self) -> u64 {
        self.now.lock().unwrap().1
    }
    #[zbus(property)]
    fn size(&self) -> u64 {
        self.size
    }
    #[zbus(property)]
    fn name(&self) -> &str {
        "Moon \"map\" é.png"
    }
    #[zbus(property, name = "Type")]
    fn media_type(&self) -> &str {
        "image/png"
    }
    #[zbus(property)]
    fn session(&self) -> OwnedObjectPath {
        SESSION.try_into().unwrap()
    }
}

/// Both properties in one signal, so that there is one event for them.
pub async fn advance(obexd: &Connection, number: u32, status: &str, transferred: u64) {
    let server = obexd.object_server();
    let transfer = server
        .interface::<_, Transfer>(transfer(number))
        .await
        .unwrap();
    *transfer.get().await.now.lock().unwrap() = (status.into(), transferred);
    changed(transfer.signal_emitter(), status, transferred).await;
}

async fn changed(emitter: &SignalEmitter<'_>, status: &str, transferred: u64) {
    let values = HashMap::from([
        ("Status", Variant::from(status)),
        ("Transferred", Variant::from(transferred)),
    ]);
    zbus::fdo::Properties::properties_changed(
        emitter,
        "org.bluez.obex.Transfer1".try_into().unwrap(),
        values,
        (&[]).into(),
    )
    .await
    .unwrap();
}

pub async fn start(bus: &Bus) -> Connection {
    bus.builder()
        .serve_at(ROOT, Obexd { transfers: 0 })
        .serve_at(ROOT, AgentManager)
        .serve_at(SESSION, Session)
        .serve_at(SESSION, Push)
        .serve_at(transfer(101), Transfer::new(2048))
        .serve_at(transfer(102), Transfer::new(2048))
        .serve_at(transfer(103), Transfer::new(2048))
        .serve_at(transfer(104), Transfer::new(2048))
        .build()
        .await
        .unwrap()
}
