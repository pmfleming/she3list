//! A made-up BlueZ on the private bus: two adapters and a few devices that exist nowhere.
//!
//! No device offers a vendor channel or Fast Pair, because the daemon opens kernel sockets
//! for these, past the bus and on the real radio of the machine.
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::{
    Connection, DBusError, ObjectPath, OwnedObjectPath, fdo, message::Header,
    object_server::SignalEmitter,
};

use super::test_bus::Bus;

pub const STUDY: &str = "/org/bluez/hci0";
pub const ATTIC: &str = "/org/bluez/hci1";

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    AuthenticationCanceled(String),
    AuthenticationFailed(String),
    AuthenticationTimeout(String),
    DoesNotExist(String),
    Failed(String),
    InvalidArguments(String),
    NotReady(String),
}

/// What the next connection attempt of any device comes to.
#[derive(Clone, Copy)]
pub enum Connects {
    Well,
    With(fn(String) -> Error),
    /// Not until the caller gives up.
    Never,
}

#[derive(Clone)]
pub struct Radio {
    pub connects: Arc<Mutex<Connects>>,
    /// Where the daemon's pairing agent is: the name of its connection and its path.
    pub agent: Arc<Mutex<Option<(String, OwnedObjectPath)>>>,
    pub held: Held,
}

/// The methods that are not answered for now, by name.
#[derive(Clone, Default)]
pub struct Held {
    methods: Arc<Mutex<Vec<&'static str>>>,
    /// The calls that were not answered at once.
    pub calls: Arc<Mutex<Vec<String>>>,
    /// The calls that were answered, in this order.
    pub answered: Arc<Mutex<Vec<String>>>,
    refused: Arc<Mutex<Vec<&'static str>>>,
    /// Those that are not answered yet.
    waiting: Arc<Mutex<Vec<String>>>,
    /// The calls that are answered all the same.
    let_through: Arc<Mutex<Vec<&'static str>>>,
    released: Arc<tokio::sync::Notify>,
}

/// What comes over the connection of the pairing agent, and so behind what the daemon says on
/// its other one.
pub const LATE_CANCEL: &str = "CancelPairing, and late";

#[allow(dead_code)] // Only the in-process test holds any.
impl Held {
    pub fn hold(&self, method: &'static str) {
        lock(&self.methods).push(method);
    }
    /// From now on `method` is answered with an error.
    pub fn refuse(&self, method: &'static str) {
        lock(&self.refused).push(method);
    }
    pub fn refuse_nothing(&self) {
        lock(&self.refused).clear();
    }
    fn may(&self, method: &str) -> Result<(), Error> {
        if lock(&self.refused).contains(&method) {
            return Err(Error::Failed("made up".into()));
        }
        Ok(())
    }
    /// How many calls of it are not answered yet.
    pub fn waiting(&self, method: &str) -> usize {
        lock(&self.waiting)
            .iter()
            .filter(|it| *it == method)
            .count()
    }
    /// How many calls of it there were that had to wait.
    pub fn count(&self, method: &str) -> usize {
        lock(&self.calls).iter().filter(|it| *it == method).count()
    }
    /// Answers one call, and holds the next ones.
    pub fn answer_one(&self, method: &'static str) {
        lock(&self.let_through).push(method);
        self.released.notify_waiters();
    }
    /// From now on every call is answered, but not those from before.
    pub fn forget(&self) {
        lock(&self.methods).clear();
    }
    pub fn release(&self) {
        self.forget();
        self.released.notify_waiters();
    }
    pub fn answer(&self, method: &str) {
        lock(&self.methods).retain(|it| *it != method);
        self.released.notify_waiters();
    }
    /// Answers `method` a moment later, when the daemon is about to stop.
    pub fn answer_later(&self, method: &'static str) {
        let held = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            held.answer(method);
        });
    }
    pub async fn pass(&self, method: &str) {
        let mut arrived = false;
        loop {
            let released = self.released.notified();
            let through = arrived && self.takes_its_turn(method);
            if through || !lock(&self.methods).contains(&method) {
                lock(&self.answered).push(method.into());
                let mut waiting = lock(&self.waiting);
                if arrived && let Some(place) = waiting.iter().position(|it| it == method) {
                    waiting.remove(place);
                }
                return;
            }
            if !std::mem::replace(&mut arrived, true) {
                lock(&self.calls).push(method.into());
                lock(&self.waiting).push(method.into());
            }
            released.await;
        }
    }
    fn takes_its_turn(&self, method: &str) -> bool {
        let mut through = lock(&self.let_through);
        let place = through.iter().position(|it| *it == method);
        place.map(|place| through.remove(place)).is_some()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

struct AgentManager(Radio);

#[zbus::interface(name = "org.bluez.AgentManager1")]
impl AgentManager {
    fn register_agent(
        &self,
        path: OwnedObjectPath,
        _capability: &str,
        #[zbus(header)] header: Header<'_>,
    ) {
        *lock(&self.0.agent) = Some((header.sender().unwrap().to_string(), path));
    }
    fn unregister_agent(&self, _path: ObjectPath<'_>) {}
}

pub struct Adapter {
    held: Held,
    address: &'static str,
    alias: Mutex<String>,
    powered: Mutex<bool>,
    discoverable: bool,
    pairable: bool,
    discoverable_timeout: u32,
    pairable_timeout: u32,
    /// Stays on once it was started, as if another program scanned too. When a scan
    /// really ends is not for the caller to know.
    discovering: Mutex<bool>,
    /// Says that it scans, and does not.
    deaf: bool,
}

#[zbus::interface(name = "org.bluez.Adapter1")]
impl Adapter {
    async fn start_discovery(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.held.pass("StartDiscovery").await;
        if !self.deaf {
            *lock(&self.discovering) = true;
            self.discovering_changed(&emitter).await?;
        }
        Ok(())
    }
    async fn stop_discovery(&self) {
        self.held.pass("StopDiscovery").await;
    }
    fn set_discovery_filter(&self, _filter: std::collections::HashMap<String, zbus::OwnedVariant>) {
    }
    async fn remove_device(
        &self,
        device: OwnedObjectPath,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> Result<(), Error> {
        self.held.pass("RemoveDevice").await;
        self.held.may("RemoveDevice")?;
        server.remove::<Device, _>(device).await?;
        Ok(())
    }

    #[zbus(property)]
    fn address(&self) -> &str {
        self.address
    }
    #[zbus(property)]
    fn address_type(&self) -> &str {
        "public"
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        lock(&self.alias).clone()
    }
    #[zbus(property)]
    async fn set_alias(&self, value: String) {
        self.held.pass("Alias").await;
        *lock(&self.alias) = value;
    }
    #[zbus(property)]
    fn powered(&self) -> bool {
        *lock(&self.powered)
    }
    #[zbus(property)]
    async fn set_powered(&self, value: bool) -> fdo::Result<()> {
        self.held.pass("before Powered").await;
        if lock(&self.held.refused).contains(&"Powered") {
            return Err(fdo::Error::Failed("not now".into()));
        }
        *lock(&self.powered) = value;
        self.held.pass("Powered").await;
        Ok(())
    }
    #[zbus(property)]
    fn discoverable(&self) -> bool {
        self.discoverable
    }
    #[zbus(property)]
    fn set_discoverable(&mut self, value: bool) {
        self.discoverable = value;
    }
    #[zbus(property)]
    fn pairable(&self) -> bool {
        self.pairable
    }
    #[zbus(property)]
    fn set_pairable(&mut self, value: bool) {
        self.pairable = value;
    }
    #[zbus(property)]
    fn discoverable_timeout(&self) -> u32 {
        self.discoverable_timeout
    }
    /// Refuses thirteen, for a patch that ends in the middle.
    #[zbus(property)]
    fn set_discoverable_timeout(&mut self, value: u32) -> fdo::Result<()> {
        if value == 13 {
            return Err(fdo::Error::Failed("not thirteen".into()));
        }
        self.discoverable_timeout = value;
        Ok(())
    }
    #[zbus(property)]
    fn pairable_timeout(&self) -> u32 {
        self.pairable_timeout
    }
    #[zbus(property)]
    fn set_pairable_timeout(&mut self, value: u32) {
        self.pairable_timeout = value;
    }
    #[zbus(property)]
    fn discovering(&self) -> bool {
        *lock(&self.discovering)
    }
    #[zbus(property)]
    async fn modalias(&self) -> &str {
        self.held.pass("Modalias").await;
        "usb:vFFFFp0001d0001"
    }
}

/// What the methods change. The properties below read it.
#[derive(Default)]
struct Link {
    paired: bool,
    connected: bool,
    /// A pairing is under way, and this ends it.
    pairing: Option<Arc<tokio::sync::Notify>>,
}

pub struct Device {
    name: &'static str,
    icon: &'static str,
    radio: Radio,
    link: Mutex<Link>,
    alias: String,
    trusted: bool,
    blocked: bool,
    wake_allowed: bool,
    rssi: i16,
}

impl Device {
    fn new(radio: &Radio, name: &'static str, icon: &'static str, paired: bool) -> Self {
        Self {
            name,
            icon,
            radio: radio.clone(),
            link: Mutex::new(Link {
                paired,
                connected: false,
                pairing: None,
            }),
            alias: name.into(),
            trusted: false,
            blocked: false,
            wake_allowed: false,
            rssi: -50,
        }
    }
    async fn connects(&self, emitter: &SignalEmitter<'_>) -> Result<(), Error> {
        self.radio.held.pass("Connect").await;
        let next = *lock(&self.radio.connects);
        match next {
            Connects::Well => {}
            Connects::With(error) => return Err(error("made up".into())),
            Connects::Never => std::future::pending().await,
        }
        lock(&self.link).connected = true;
        Ok(self.connected_changed(emitter).await?)
    }
    /// The other side has asked for it, and BlueZ says so.
    pub async fn is_paired_from_there(&self, emitter: &SignalEmitter<'_>) {
        lock(&self.link).paired = true;
        self.paired_changed(emitter).await.unwrap();
    }
    #[allow(dead_code)] // Only the socket test looks.
    pub fn is_trusted(&self) -> bool {
        self.trusted
    }
    pub async fn heard(&self, emitter: &SignalEmitter<'_>) {
        let rssi = std::collections::HashMap::from([("RSSI", zbus::Variant::from(self.rssi))]);
        let interface = "org.bluez.Device1".try_into().unwrap();
        fdo::Properties::properties_changed(emitter, interface, rssi, (&[]).into())
            .await
            .unwrap();
    }
}

#[zbus::interface(name = "org.bluez.Device1")]
impl Device {
    async fn pair(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> Result<(), Error> {
        let cancelled = Arc::new(tokio::sync::Notify::new());
        lock(&self.link).pairing = Some(Arc::clone(&cancelled));
        let goes_on = tokio::select! {
            () = self.radio.held.pass("Pair") => true,
            () = cancelled.notified() => false,
        };
        lock(&self.link).pairing = None;
        if !goes_on {
            return Err(Error::AuthenticationCanceled("made up".into()));
        }
        lock(&self.link).paired = true;
        Ok(self.paired_changed(&emitter).await?)
    }
    async fn cancel_pairing(&self, #[zbus(header)] header: Header<'_>) -> Result<(), Error> {
        let agent = lock(&self.radio.agent).clone().map(|(name, _)| name);
        let of_agent = header.sender().map(|it| it.to_string()) == agent;
        let method = if of_agent {
            LATE_CANCEL
        } else {
            "CancelPairing"
        };
        self.radio.held.pass(method).await;
        self.radio.held.may("CancelPairing")?;
        let pairing = lock(&self.link).pairing.clone();
        let pairing = pairing.ok_or_else(|| Error::DoesNotExist("made up".into()))?;
        pairing.notify_one();
        Ok(())
    }
    async fn connect(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.connects(&emitter).await
    }
    async fn disconnect(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        self.radio.held.pass("before Disconnect").await;
        lock(&self.link).connected = false;
        self.radio.held.pass("Disconnect").await;
        Self::disconnected(&emitter, "org.bluez.Reason.Local", "Connection terminated").await?;
        Ok(self.connected_changed(&emitter).await?)
    }
    #[zbus(signal)]
    async fn disconnected(
        emitter: &SignalEmitter<'_>,
        reason: &str,
        message: &str,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn name(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn alias(&self) -> &str {
        &self.alias
    }
    /// An empty alias gives the name back, as in BlueZ.
    #[zbus(property)]
    fn set_alias(&mut self, value: String) {
        self.alias = if value.is_empty() {
            self.name.into()
        } else {
            value
        };
    }
    #[zbus(property)]
    fn address_type(&self) -> &str {
        "random"
    }
    #[zbus(property)]
    fn icon(&self) -> &str {
        self.icon
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        lock(&self.link).paired
    }
    #[zbus(property)]
    fn bonded(&self) -> bool {
        lock(&self.link).paired
    }
    #[zbus(property)]
    fn connected(&self) -> bool {
        lock(&self.link).connected
    }
    #[zbus(property)]
    fn trusted(&self) -> bool {
        self.trusted
    }
    #[zbus(property)]
    fn set_trusted(&mut self, value: bool) {
        self.trusted = value;
    }
    #[zbus(property)]
    fn blocked(&self) -> bool {
        self.blocked
    }
    #[zbus(property)]
    fn set_blocked(&mut self, value: bool) {
        self.blocked = value;
    }
    #[zbus(property)]
    fn wake_allowed(&self) -> bool {
        self.wake_allowed
    }
    #[zbus(property)]
    fn set_wake_allowed(&mut self, value: bool) {
        self.wake_allowed = value;
    }
    #[zbus(property)]
    fn services_resolved(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn legacy_pairing(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn modalias(&self) -> &str {
        "bluetooth:vFFFFp0002d0100"
    }
    #[zbus(property, name = "UUIDs")]
    fn uuids(&self) -> Vec<&str> {
        // Object push and audio sink, by their assigned numbers.
        vec![
            "00001105-0000-1000-8000-00805f9b34fb",
            "0000110b-0000-1000-8000-00805f9b34fb",
        ]
    }
    #[zbus(property, name = "RSSI")]
    fn rssi(&self) -> i16 {
        self.rssi
    }
}

struct Battery(u8);

#[zbus::interface(name = "org.bluez.Battery1")]
impl Battery {
    #[zbus(property)]
    fn percentage(&self) -> u8 {
        self.0
    }
}

/// The path of a device, with the last byte of its address. The addresses are of the
/// locally administered kind, which no maker is given.
pub fn device(adapter: &str, last: &str) -> String {
    format!("{adapter}/dev_02_00_00_00_00_{last}")
}

pub async fn start(bus: &Bus, radio: &Radio) -> Connection {
    serve(bus.builder(), radio).await
}

/// As [`start`]. It is not called `org.bluez` yet, and what it does not have then, it never had.
#[allow(dead_code)] // Only the socket test does.
pub async fn before_its_name(bus: &Bus, radio: &Radio) -> Connection {
    with_objects(bus.builder(), radio).build().await.unwrap()
}

fn adapter(radio: &Radio, address: &'static str, alias: &str, powered: bool) -> Adapter {
    Adapter {
        held: radio.held.clone(),
        address,
        alias: Mutex::new(alias.into()),
        powered: Mutex::new(powered),
        discoverable: false,
        pairable: true,
        discoverable_timeout: 180,
        pairable_timeout: 0,
        discovering: Mutex::new(false),
        deaf: false,
    }
}

/// The adapter of the study is pulled out and put in again.
#[allow(dead_code)] // Only the socket test does.
pub async fn study_goes_and_comes(bluez: &Connection, radio: &Radio) {
    study_goes(bluez).await;
    study_comes(bluez, radio).await;
}

pub async fn study_goes(bluez: &Connection) {
    let server = bluez.object_server();
    server.remove::<Adapter, _>(STUDY).await.unwrap();
}

pub async fn study_comes(bluez: &Connection, radio: &Radio) {
    let study = adapter(radio, "02:00:00:00:00:A0", "Study", true);
    let new = bluez.object_server().at(STUDY, study).await.unwrap();
    assert!(new.is_none());
}

pub async fn serve(bus: zbus::connection::Builder<'_>, radio: &Radio) -> Connection {
    let bluez = with_objects(bus, radio).name("org.bluez");
    bluez.build().await.unwrap()
}

fn with_objects<'a>(
    bus: zbus::connection::Builder<'a>,
    radio: &Radio,
) -> zbus::connection::Builder<'a> {
    let adapter = |address, alias, powered| adapter(radio, address, alias, powered);
    let lantern = device(STUDY, "01");
    let mut attic = adapter("02:00:00:00:00:A1", "Attic", false);
    attic.deaf = true;
    bus.serve_at("/", fdo::ObjectManager)
        .serve_at("/org/bluez", AgentManager(radio.clone()))
        .serve_at(STUDY, adapter("02:00:00:00:00:A0", "Study", true))
        .serve_at(ATTIC, attic)
        .serve_at(
            lantern.clone(),
            Device::new(radio, "Paper Lantern", "audio-headset", true),
        )
        .serve_at(lantern, Battery(70))
        .serve_at(
            device(STUDY, "02"),
            Device::new(radio, "Tin Keyboard", "input-keyboard", false),
        )
        .serve_at(
            device(STUDY, "03"),
            Device::new(radio, "Glass Speaker", "audio-card", false),
        )
        .serve_at(
            device(ATTIC, "04"),
            Device::new(radio, "Attic \"Bell\" é", "phone", true),
        )
}

/// The keyboard is there again, and nobody has paired it.
#[allow(dead_code)] // Only the socket test removes it.
pub async fn keyboard_comes(bluez: &Connection, radio: &Radio) {
    let keyboard = Device::new(radio, "Tin Keyboard", "input-keyboard", false);
    let server = bluez.object_server();
    let new = server.at(device(STUDY, "02"), keyboard).await.unwrap();
    assert!(new.is_none());
}

/// More paired devices, with names as long as Bluetooth allows.
#[allow(dead_code)] // Only the tests of the program need so many.
pub async fn many(bluez: &Connection, radio: &Radio) {
    let name: &str = Box::leak("é".repeat(124).into_boxed_str());
    for number in 0x10..0xe0 {
        let path = device(ATTIC, &format!("{number:02X}"));
        let more = Device::new(radio, name, "audio-headset", true);
        assert!(
            bluez
                .object_server()
                .at(path, more)
                .await
                .unwrap()
                .is_none()
        );
    }
}

/// The lantern is there again, paired.
#[allow(dead_code)] // Only the socket test removes it.
pub async fn lantern_comes(bluez: &Connection, radio: &Radio) {
    lantern(bluez, radio, true).await;
}

/// A search finds it, and nobody has paired it.
#[allow(dead_code)] // Only the socket test does.
pub async fn lantern_is_found(bluez: &Connection, radio: &Radio) {
    lantern(bluez, radio, false).await;
}

async fn lantern(bluez: &Connection, radio: &Radio, paired: bool) {
    let lantern = Device::new(radio, "Paper Lantern", "audio-headset", paired);
    let server = bluez.object_server();
    let new = server.at(device(STUDY, "01"), lantern).await.unwrap();
    assert!(new.is_none());
}
