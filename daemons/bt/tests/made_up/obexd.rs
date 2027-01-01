//! A made-up obexd: it takes files and offers some, and nothing leaves the process.
use std::{collections::HashMap, sync::Mutex};
use zbus::{
    Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, message::Header,
    object_server::SignalEmitter,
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

/// What the daemon asked for, and what gets no answer for now.
#[derive(Clone, Default)]
pub struct Desk {
    pub asked: std::sync::Arc<Mutex<Vec<&'static str>>>,
    pub held: super::bluez::Held,
    /// Who asks the person about files that are offered.
    agent: std::sync::Arc<Mutex<Option<Agent>>>,
}

/// It has no name on the bus but that of its connection, and obexd knows it from there.
#[derive(Clone)]
pub struct Agent {
    name: String,
    path: OwnedObjectPath,
}

impl Agent {
    pub async fn call<B>(&self, obexd: &Connection, method: &str, body: &B) -> zbus::Result<()>
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        let interface = Some("org.bluez.obex.Agent1");
        let (name, path) = (Some(self.name.as_str()), self.path.as_str());
        obexd
            .call_method(name, path, interface, method, body)
            .await?;
        Ok(())
    }
}

impl Desk {
    /// It holds the same calls as BlueZ.
    pub fn new(held: &super::bluez::Held) -> Self {
        Self {
            held: held.clone(),
            ..Default::default()
        }
    }
    pub fn agent(&self) -> Agent {
        let agent = self.agent.lock().unwrap().clone();
        agent.expect("nobody asks about files")
    }
    async fn ask(&self, method: &'static str) {
        self.asked.lock().unwrap().push(method);
        self.held.pass(method).await;
    }
}

struct Obexd {
    transfers: u32,
    desk: Desk,
}

#[zbus::interface(name = "org.bluez.obex.Client1")]
impl Obexd {
    async fn create_session(
        &self,
        destination: &str,
        _args: HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, Error> {
        self.desk.ask("CreateSession").await;
        if destination.ends_with("04") {
            return Err(Error::Failed("made up".into()));
        }
        Ok(SESSION.try_into().unwrap())
    }
    async fn remove_session(&self, _session: OwnedObjectPath) {
        self.desk.ask("RemoveSession").await;
    }
}

struct AgentManager(Desk);

#[zbus::interface(name = "org.bluez.obex.AgentManager1")]
impl AgentManager {
    async fn register_agent(&self, path: OwnedObjectPath, #[zbus(header)] header: Header<'_>) {
        let name = header.sender().unwrap().to_string();
        *self.0.agent.lock().unwrap() = Some(Agent { name, path });
        self.0.held.pass("RegisterAgent").await;
    }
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

struct Push(Desk);

#[zbus::interface(name = "org.bluez.obex.ObjectPush1")]
impl Push {
    async fn send_file(
        &self,
        _path: &str,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> Result<(OwnedObjectPath, HashMap<String, OwnedVariant>), Error> {
        self.0.ask("SendFile").await;
        let obexd = server.interface::<_, Obexd>(ROOT).await?;
        let number = {
            let mut obexd = obexd.get_mut().await;
            obexd.transfers += 1;
            obexd.transfers
        };
        let path = transfer(number);
        let transfer = Transfer::new(1000, &self.0);
        server.at(path.as_str(), transfer).await?;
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
    desk: Desk,
    size: u64,
    now: Mutex<(String, u64)>,
}

impl Transfer {
    fn new(size: u64, desk: &Desk) -> Self {
        Self {
            desk: desk.clone(),
            size,
            now: Mutex::new(("queued".into(), 0)),
        }
    }
}

#[zbus::interface(name = "org.bluez.obex.Transfer1")]
impl Transfer {
    async fn cancel(&self) {
        self.desk.ask("Cancel").await;
    }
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
    serve(bus.builder(), &Desk::default()).await
}

pub async fn serve(bus: zbus::connection::Builder<'_>, desk: &Desk) -> Connection {
    let obexd = Obexd {
        transfers: 0,
        desk: desk.clone(),
    };
    bus.serve_at(ROOT, obexd)
        .serve_at(ROOT, AgentManager(desk.clone()))
        .serve_at(SESSION, Session)
        .serve_at(SESSION, Push(desk.clone()))
        .serve_at(transfer(101), Transfer::new(2048, desk))
        .serve_at(transfer(102), Transfer::new(2048, desk))
        .serve_at(transfer(103), Transfer::new(2048, desk))
        .serve_at(transfer(104), Transfer::new(2048, desk))
        .build()
        .await
        .unwrap()
}
