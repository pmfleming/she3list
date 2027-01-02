//! Scripted NetworkManager boundary: real D-Bus, no host networking or subprocesses.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio::sync::watch;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedObjectPath, OwnedVariant};

use super::TestPeer;
use crate::command::{CommandFailure, CommandOutput, CommandRequest, CommandRunner};
use crate::daemon_runtime::{Operation, Progress};
use crate::nm::{ConnectionSettings, NM_PATH, Nm, SETTINGS_PATH};
use crate::variant::value_map;

pub(crate) const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/1";
pub(crate) const PROFILE: &str = "/org/freedesktop/NetworkManager/Settings/1";
pub(crate) const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
/// A second connection, for [`State::second`].
pub(crate) const ACTIVE2: &str = "/org/freedesktop/NetworkManager/ActiveConnection/2";
const AGENT_MANAGER: &str = "/org/freedesktop/NetworkManager/AgentManager";
const AP1: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";
const AP2: &str = "/org/freedesktop/NetworkManager/AccessPoint/2";

pub(crate) mod saved_activation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Connected,
    DhcpFailed,
    NoSecrets,
    /// The access point ended it, which it does when the password is wrong.
    WrongPassword,
    /// It did not come up, and nobody says why.
    NotActivated,
    AwaitingSecrets,
    CancelBeforeWait,
    CancelOnSuccess,
}

/// What NetworkManager says no with when it is asked to end or to scan.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.NetworkManager")]
enum No {
    #[zbus(error)]
    ZBus(zbus::Error),
    ConnectionNotActive(String),
    PermissionDenied(String),
    #[zbus(name = "Device.NotAllowed")]
    NotAllowed(String),
    #[zbus(name = "Device.Failed")]
    CannotScan(String),
}

pub(crate) struct State {
    script: VecDeque<Outcome>,
    pub(crate) current: Option<Outcome>,
    pub(crate) on_activate: Option<Arc<dyn Fn(ConnectionSettings) + Send + Sync>>,
    ap: String,
    pub(crate) rsn_flags: u32,
    /// The Wi-Fi device is an access point itself.
    pub(crate) hotspot: bool,
    vpn: bool,
    pub(crate) settings: ConnectionSettings,
    /// Other profiles with the same settings, see [`FakeNm::save_profiles`].
    pub(crate) others: Vec<OwnedObjectPath>,
    pub(crate) persist: Option<String>,
    pub(crate) activations: Vec<String>,
    pub(crate) deactivated: Vec<String>,
    pub(crate) deleted: usize,
    pub(crate) added: usize,
    pub(crate) updates: usize,
    pub(crate) secret_probes: usize,
    pub(crate) connectivity_checks: usize,
    /// `Some(true)` ends a requested scan at once, `Some(false)` never. Without it
    /// this NetworkManager cannot scan.
    pub(crate) scans: Option<bool>,
    /// The Wi-Fi device is not ready.
    pub(crate) unavailable: bool,
    /// Somebody else has just let it scan, so it does not scan again yet.
    pub(crate) has_just_scanned: bool,
    /// A connection ends by itself in the moment before it is asked to.
    pub(crate) ends_by_itself: bool,
    /// The same as soon as somebody has seen that it is connected.
    pub(crate) ends_once_seen: bool,
    /// This user may not end a connection.
    pub(crate) keeps_connections: bool,
    last_scan: i64,
    /// The connection leads to a sign-in page instead of the internet.
    pub(crate) captive: bool,
    /// It led to one, and somebody signed in there.
    pub(crate) signed_in: bool,
    /// Beside the connection of the script there is another one of its kind.
    pub(crate) second: bool,
    pub(crate) cancellation: Arc<AtomicBool>,
    /// `Some` keeps back what the settings of a profile are, and counts who waits.
    pub(crate) unanswered: Option<usize>,
    /// This user may not read them.
    pub(crate) hides_profiles: bool,
    /// Nor this property of a hotspot.
    pub(crate) hides: Option<&'static str>,
    /// How often the profiles were listed.
    pub(crate) lists: usize,
    /// The profile has just gone.
    pub(crate) profile_is_gone: bool,
    /// The active connection has just ended, and names no profile any more.
    pub(crate) names_no_profile: bool,
    /// Somebody cancels while a profile that did not connect is taken away again.
    pub(crate) cancelled_on_delete: bool,
    /// NetworkManager goes away in the same moment.
    pub(crate) gone_on_delete: bool,
    /// This user may not delete a profile.
    pub(crate) keeps_profiles: bool,
    /// How often the counters of the device are read, in milliseconds. 0 is never.
    pub(crate) refresh_rate: u32,
    /// This user may not change a radio.
    pub(crate) denied: bool,
    /// It takes no change of a property any more, which is the first thing that it does when it
    /// stops. To read one goes on.
    pub(crate) no_sets: bool,
    /// It stops, and has no answer to a method.
    pub(crate) stopping: bool,
    wireless_enabled: bool,
    wwan_enabled: bool,
    /// Who registered as an agent for secrets.
    pub(crate) agent: Option<String>,
}

impl State {
    fn activate(&mut self, specific: &str) -> OwnedObjectPath {
        self.activations.push(specific.to_string());
        // Without one it takes the access point that it likes best.
        self.ap = if specific == "/" { AP1 } else { specific }.to_string();
        self.current = Some(
            self.script
                .pop_front()
                .expect("unexpected extra activation"),
        );
        if self.current == Some(Outcome::CancelBeforeWait) {
            self.cancellation.store(true, Ordering::Release);
        }
        if let Some(callback) = self.on_activate.as_ref().map(Arc::clone) {
            let settings = self.settings.clone();
            std::thread::spawn(move || callback(settings));
        }
        path(ACTIVE)
    }

    fn allowed(&self, property: &str) -> zbus::fdo::Result<()> {
        if self.denied {
            return Err(zbus::fdo::Error::AccessDenied("not for this user".into()));
        }
        if self.no_sets {
            let why = format!("Cannot authenticate setting property {property}");
            return Err(zbus::fdo::Error::AuthFailed(why));
        }
        Ok(())
    }

    fn readable(&self, property: &str) -> zbus::fdo::Result<()> {
        if self.hides == Some(property) {
            return Err(zbus::fdo::Error::AccessDenied("not for this user".into()));
        }
        Ok(())
    }

    fn active_state(&mut self) -> u32 {
        match self.current {
            Some(Outcome::Connected) => 2,
            Some(Outcome::CancelOnSuccess) => {
                self.cancellation.store(true, Ordering::Release);
                if self.ends_once_seen {
                    (self.current, self.ends_by_itself) = (None, true);
                }
                2
            }
            Some(Outcome::CancelBeforeWait | Outcome::AwaitingSecrets) => 1,
            _ => 4,
        }
    }
}

pub(crate) struct FakeNm {
    pub(crate) nm: Nm,
    pub(crate) state: Arc<Mutex<State>>,
    pub(crate) peer: TestPeer,
}

impl FakeNm {
    pub(crate) fn new(script: impl IntoIterator<Item = Outcome>, vpn: bool) -> Result<Self> {
        Self::with_peer(TestPeer::new(":1.0", ":1.1"), script, vpn, ":1.0")
    }

    pub(crate) fn on_bus(
        bus: &super::bus::TestBus,
        script: impl IntoIterator<Item = Outcome>,
    ) -> Result<Self> {
        Self::with_peer(TestPeer::on_bus(bus)?, script, false, crate::nm::NM_DEST)
    }

    /// The same, and the one saved profile is a VPN.
    pub(crate) fn vpn_on_bus(
        bus: &super::bus::TestBus,
        script: impl IntoIterator<Item = Outcome>,
    ) -> Result<Self> {
        Self::with_peer(TestPeer::on_bus(bus)?, script, true, crate::nm::NM_DEST)
    }

    /// Takes an agent for secrets, which it does not without this.
    pub(crate) fn take_agents(&self) -> Result<()> {
        let server = self.peer.server.object_server();
        server.at(AGENT_MANAGER, AgentManager(self.state.clone()))?;
        Ok(())
    }

    /// Has this many profiles, all with the same settings, once it has settings.
    pub(crate) fn save_profiles(&self, count: usize) -> Result<()> {
        let server = self.peer.server.object_server();
        for number in 2..=count {
            let path = path(&format!("{SETTINGS_PATH}/{number}"));
            server.at(path.clone(), Profile(self.state.clone()))?;
            self.state.lock().unwrap().others.push(path);
        }
        Ok(())
    }

    /// The object of the active connection is not there any more.
    pub(crate) async fn forget_connection(&self) -> Result<()> {
        let server = self.peer.server.inner().object_server();
        server.remove::<Active, _>(ACTIVE).await?;
        Ok(())
    }

    fn with_peer(
        peer: TestPeer,
        script: impl IntoIterator<Item = Outcome>,
        vpn: bool,
        destination: &str,
    ) -> Result<Self> {
        let settings = if vpn {
            ConnectionSettings::from([(
                "connection".into(),
                value_map([
                    ("id", "Test VPN".into()),
                    ("uuid", "test-vpn".into()),
                    ("type", "vpn".into()),
                ])?,
            )])
        } else {
            ConnectionSettings::new()
        };
        let state = Arc::new(Mutex::new(State {
            script: script.into_iter().collect(),
            current: None,
            on_activate: None,
            ap: AP1.into(),
            rsn_flags: 0,
            hotspot: false,
            vpn,
            settings,
            others: Vec::new(),
            persist: None,
            activations: Vec::new(),
            deactivated: Vec::new(),
            deleted: 0,
            added: 0,
            updates: 0,
            secret_probes: 0,
            connectivity_checks: 0,
            scans: None,
            unavailable: false,
            has_just_scanned: false,
            ends_by_itself: false,
            ends_once_seen: false,
            keeps_connections: false,
            last_scan: -1,
            captive: false,
            signed_in: false,
            second: false,
            cancellation: Arc::new(AtomicBool::new(false)),
            unanswered: None,
            hides_profiles: false,
            hides: None,
            lists: 0,
            profile_is_gone: false,
            names_no_profile: false,
            cancelled_on_delete: false,
            gone_on_delete: false,
            keeps_profiles: false,
            refresh_rate: 0,
            denied: false,
            no_sets: false,
            stopping: false,
            wireless_enabled: true,
            wwan_enabled: false,
            agent: None,
        }));
        let server = peer.server.object_server();
        server.at(NM_PATH, Manager(state.clone()))?;
        server.at(SETTINGS_PATH, Settings(state.clone()))?;
        server.at(PROFILE, Profile(state.clone()))?;
        server.at(DEVICE, Device(state.clone()))?;
        server.at(DEVICE, Wireless(state.clone()))?;
        server.at(DEVICE, Statistics(state.clone()))?;
        server.at(AP1, AccessPoint(5180, "00:11:22:33:44:55", state.clone()))?;
        server.at(AP2, AccessPoint(2412, "00:11:22:33:44:66", state.clone()))?;
        server.at(ACTIVE, Active(state.clone(), "test-vpn"))?;
        server.at(ACTIVE2, Active(state.clone(), "test-vpn-2"))?;
        server.at(ACTIVE, Vpn(state.clone()))?;
        let nm = Nm::with_connection_runner_destination_and_telemetry(
            peer.client.clone(),
            Arc::new(FakeCommands),
            destination,
            Arc::new(crate::nl80211::UnavailableWirelessTelemetry),
        )?;
        Ok(Self { nm, state, peer })
    }

    pub(crate) fn cancellation(&self) -> Arc<AtomicBool> {
        self.state.lock().unwrap().cancellation.clone()
    }

    /// An operation of this NetworkManager for its work to run in, and what it tells. What
    /// the script cancels is this operation.
    pub(crate) fn operation<S: Progress>(
        &self,
        first: S,
    ) -> Result<(Operation<S>, watch::Receiver<S>)> {
        let (operation, told) = Operation::alone(self.nm.scoped()?, first);
        self.state.lock().unwrap().cancellation = operation.shared_cancellation();
        Ok((operation, told))
    }
}

fn path(value: &str) -> OwnedObjectPath {
    value.try_into().unwrap()
}

struct FakeCommands;
impl CommandRunner for FakeCommands {
    fn run(
        &self,
        _: &CommandRequest,
        _: Option<&AtomicBool>,
    ) -> Result<CommandOutput, CommandFailure> {
        Ok(CommandOutput {
            stdout: "IP4.ADDRESS[1]:192.0.2.2/24\n".into(),
            stderr: String::new(),
        })
    }
}

struct Manager(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    fn get_devices(&self) -> zbus::fdo::Result<Vec<OwnedObjectPath>> {
        if self.0.lock().unwrap().stopping {
            let why = "NetworkManager is exiting";
            return Err(zbus::fdo::Error::Failed(why.into()));
        }
        Ok(vec![path(DEVICE)])
    }
    fn check_connectivity(&self) -> u32 {
        self.0.lock().unwrap().connectivity_checks += 1;
        if self.0.lock().unwrap().captive { 2 } else { 4 }
    }
    #[zbus(property)]
    fn connectivity(&self) -> u32 {
        // Internet reachability may still be unknown when the link is ready.
        let state = self.0.lock().unwrap();
        match (state.captive, state.signed_in) {
            (true, _) => 2,
            (false, true) => 4,
            (false, false) => 0,
        }
    }
    #[zbus(property)]
    fn version(&self) -> &str {
        "1.56.0"
    }
    #[zbus(property)]
    fn connectivity_check_uri(&self) -> &str {
        if self.0.lock().unwrap().captive {
            "http://192.0.2.1/check"
        } else {
            ""
        }
    }
    #[zbus(property)]
    fn primary_connection(&self) -> OwnedObjectPath {
        let state = self.0.lock().unwrap();
        path(
            if (state.captive || state.signed_in) && state.current.is_some() {
                ACTIVE
            } else {
                "/"
            },
        )
    }
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.0.lock().unwrap().wireless_enabled
    }
    #[zbus(property)]
    fn set_wireless_enabled(&self, enabled: bool) -> zbus::fdo::Result<()> {
        let mut state = self.0.lock().unwrap();
        state.allowed("WirelessEnabled")?;
        state.wireless_enabled = enabled;
        Ok(())
    }
    #[zbus(property)]
    fn wwan_enabled(&self) -> bool {
        self.0.lock().unwrap().wwan_enabled
    }
    #[zbus(property)]
    fn set_wwan_enabled(&self, enabled: bool) -> zbus::fdo::Result<()> {
        let mut state = self.0.lock().unwrap();
        state.allowed("WwanEnabled")?;
        state.wwan_enabled = enabled;
        Ok(())
    }
    #[zbus(property)]
    fn active_connections(&self) -> Vec<OwnedObjectPath> {
        let state = self.0.lock().unwrap();
        let first = state.current.is_some().then(|| path(ACTIVE));
        first
            .into_iter()
            .chain(state.second.then(|| path(ACTIVE2)))
            .collect()
    }
    async fn add_and_activate_connection(
        &self,
        mut settings: ConnectionSettings,
        device: OwnedObjectPath,
        specific: OwnedObjectPath,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert_eq!(device.as_str(), DEVICE);
        // NM completes partial visible profiles using the selected access point.
        let connection = settings.entry("connection".into()).or_default();
        let completed = [
            ("id", "Example"),
            ("uuid", "test-vpn"),
            ("type", "802-11-wireless"),
        ];
        for (key, value) in completed {
            let whole = || crate::variant::owned_value(value).unwrap();
            connection.entry(key.into()).or_insert_with(whole);
        }
        if specific.as_str() != "/" {
            settings
                .entry("802-11-wireless".into())
                .or_default()
                .entry("ssid".into())
                .or_insert_with(|| crate::variant::owned_value(b"Example".to_vec()).unwrap());
        }
        let active = {
            let mut state = self.0.lock().unwrap();
            state.added += 1;
            state.settings = settings;
            state.activate(specific.as_str())
        };
        self.active_connections_changed(&emitter).await.unwrap();
        (path(PROFILE), active)
    }
    async fn add_and_activate_connection2(
        &self,
        settings: ConnectionSettings,
        device: OwnedObjectPath,
        specific: OwnedObjectPath,
        options: HashMap<String, OwnedVariant>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> (
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedVariant>,
    ) {
        assert_eq!(
            crate::variant::value_string(&options["persist"]).as_deref(),
            Some("volatile")
        );
        {
            let mut state = self.0.lock().unwrap();
            state.persist = crate::variant::value_string(&options["persist"]);
            state.hotspot = settings
                .get("802-11-wireless")
                .and_then(|values| crate::variant::setting::<&str>(values, "mode"))
                == Some("ap");
        }
        let (profile, active) = self
            .add_and_activate_connection(settings, device, specific, emitter)
            .await;
        (profile, active, HashMap::new())
    }
    async fn activate_connection(
        &self,
        profile: OwnedObjectPath,
        _device: OwnedObjectPath,
        specific: OwnedObjectPath,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> OwnedObjectPath {
        assert_eq!(profile.as_str(), PROFILE);
        let active = self.0.lock().unwrap().activate(specific.as_str());
        self.active_connections_changed(&emitter).await.unwrap();
        active
    }
    async fn deactivate_connection(
        &self,
        active: OwnedObjectPath,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), No> {
        {
            let mut state = self.0.lock().unwrap();
            if state.ends_by_itself {
                return Err(No::ConnectionNotActive(
                    "The connection was not active.".into(),
                ));
            }
            if state.keeps_connections {
                return Err(No::PermissionDenied("not for this user".into()));
            }
            state.deactivated.push(active.to_string());
            if active.as_str() == ACTIVE2 {
                state.second = false;
            } else {
                state.current = None;
            }
        }
        self.active_connections_changed(&emitter).await.unwrap();
        Ok(())
    }
}

struct AgentManager(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.AgentManager")]
impl AgentManager {
    fn register_with_capabilities(
        &self,
        _id: &str,
        _capabilities: u32,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        self.0.lock().unwrap().agent = header.sender().map(ToString::to_string);
    }
}

struct Settings(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl Settings {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        let mut state = self.0.lock().unwrap();
        state.lists += 1;
        if state.settings.is_empty() || state.profile_is_gone {
            return vec![];
        }
        let others = state.others.iter().cloned();
        std::iter::once(path(PROFILE)).chain(others).collect()
    }
}
struct Profile(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Profile {
    #[zbus(property(emits_changed_signal = "false"))]
    fn version_id(&self) -> u64 {
        self.0.lock().unwrap().updates as u64 + 1
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn unsaved(&self) -> bool {
        self.flags() != 0
    }
    /// Not saved and volatile, as the one who made it wanted, or none.
    #[zbus(property(emits_changed_signal = "false"))]
    fn flags(&self) -> u32 {
        match self.0.lock().unwrap().persist.as_deref() {
            Some("volatile") => 0x1 | 0x4,
            _ => 0,
        }
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn filename(&self) -> &str {
        "/etc/NetworkManager/system-connections/example"
    }
    fn update2(
        &self,
        settings: ConnectionSettings,
        _flags: u32,
        _args: HashMap<String, OwnedVariant>,
    ) -> HashMap<String, OwnedVariant> {
        self.update(settings);
        HashMap::new()
    }
    async fn get_settings(&self) -> zbus::fdo::Result<ConnectionSettings> {
        if let Some(waiting) = &mut self.0.lock().unwrap().unanswered {
            *waiting += 1;
        }
        while self.0.lock().unwrap().unanswered.is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let state = self.0.lock().unwrap();
        if state.profile_is_gone {
            let why = "Object does not exist at path";
            return Err(zbus::fdo::Error::UnknownMethod(why.into()));
        }
        if state.hides_profiles {
            return Err(zbus::fdo::Error::AccessDenied("not for this user".into()));
        }
        Ok(state.settings.clone())
    }
    fn update(&self, settings: ConnectionSettings) {
        let mut state = self.0.lock().unwrap();
        state.updates += 1;
        state.settings = settings;
    }
    fn get_secrets(&self, _setting: &str) -> zbus::fdo::Result<ConnectionSettings> {
        self.0.lock().unwrap().secret_probes += 1;
        Err(zbus::fdo::Error::Failed(
            "Agent-owned secrets are not visible through profile GetSecrets".into(),
        ))
    }
    async fn delete(&self, #[zbus(connection)] bus: &zbus::Connection) -> zbus::fdo::Result<()> {
        let is_gone = {
            let mut state = self.0.lock().unwrap();
            if state.keeps_profiles {
                return Err(zbus::fdo::Error::AccessDenied("not for this user".into()));
            }
            state.deleted += 1;
            state.settings.clear();
            if state.cancelled_on_delete {
                state.cancellation.store(true, Ordering::Release);
            }
            state.gone_on_delete
        };
        if is_gone {
            bus.release_name(crate::nm::NM_DEST).await.unwrap();
        }
        Ok(())
    }
}
struct Device(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn interface(&self) -> &str {
        "test-wifi"
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn active_connection(&self) -> zbus::fdo::Result<OwnedObjectPath> {
        let state = self.0.lock().unwrap();
        state.readable("ActiveConnection")?;
        Ok(path(if state.current.is_some() { ACTIVE } else { "/" }))
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn available_connections(&self) -> Vec<OwnedObjectPath> {
        Settings(self.0.clone()).list_connections()
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn state(&self) -> u32 {
        if self.0.lock().unwrap().unavailable {
            20
        } else if matches!(
            self.0.lock().unwrap().current,
            Some(Outcome::Connected | Outcome::CancelOnSuccess)
        ) {
            100
        } else if self.0.lock().unwrap().current == Some(Outcome::AwaitingSecrets) {
            60 // NM_DEVICE_STATE_NEED_AUTH, not disconnected while prompting.
        } else {
            30
        }
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn state_reason(&self) -> (u32, u32) {
        let reason = match self.0.lock().unwrap().current {
            Some(Outcome::DhcpFailed) => 17,
            Some(Outcome::NoSecrets) => 7,
            Some(Outcome::WrongPassword) => 8,
            Some(Outcome::NotActivated) => 1,
            _ => 0,
        };
        (self.state(), reason)
    }
}
struct Wireless(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    fn get_access_points(&self) -> Vec<OwnedObjectPath> {
        vec![path(AP1), path(AP2)]
    }
    async fn request_scan(
        &self,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), No> {
        {
            let mut state = self.0.lock().unwrap();
            if state.unavailable {
                return Err(No::NotAllowed(
                    "Scanning not allowed while unavailable".into(),
                ));
            }
            if state.has_just_scanned {
                return Err(No::NotAllowed(
                    "Scanning not allowed immediately following previous scan".into(),
                ));
            }
            match state.scans {
                Some(true) => state.last_scan = crate::nm::boottime_ms().unwrap_or(1),
                Some(false) => {}
                None => return Err(No::CannotScan("this one cannot scan".into())),
            }
        }
        self.last_scan_changed(&emitter).await?;
        Ok(())
    }
    #[zbus(property)]
    fn last_scan(&self) -> i64 {
        self.0.lock().unwrap().last_scan
    }
    #[zbus(property)]
    fn wireless_capabilities(&self) -> u32 {
        0x640
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn mode(&self) -> zbus::fdo::Result<u32> {
        let state = self.0.lock().unwrap();
        state.readable("Mode")?;
        Ok(if state.hotspot { 3 } else { 2 })
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn active_access_point(&self) -> OwnedObjectPath {
        let state = self.0.lock().unwrap();
        if matches!(
            state.current,
            Some(Outcome::Connected | Outcome::CancelOnSuccess)
        ) {
            path(&state.ap)
        } else {
            path("/")
        }
    }
}
struct Statistics(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Statistics")]
impl Statistics {
    #[zbus(property)]
    fn refresh_rate_ms(&self) -> u32 {
        self.0.lock().unwrap().refresh_rate
    }
    #[zbus(property)]
    fn set_refresh_rate_ms(&self, rate: u32) {
        self.0.lock().unwrap().refresh_rate = rate;
    }
    #[zbus(property)]
    fn rx_bytes(&self) -> u64 {
        4_294_967_296
    }
    #[zbus(property)]
    fn tx_bytes(&self) -> u64 {
        1_073_741_824
    }
}
struct AccessPoint(u32, &'static str, Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl AccessPoint {
    #[zbus(property)]
    fn flags(&self) -> u32 {
        u32::from(self.2.lock().unwrap().rsn_flags != 0)
    }
    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        self.2.lock().unwrap().rsn_flags
    }
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        b"Example".to_vec()
    }
    #[zbus(property)]
    fn frequency(&self) -> u32 {
        self.0
    }
    #[zbus(property)]
    fn hw_address(&self) -> &str {
        self.1
    }
}
struct Active(Arc<Mutex<State>>, &'static str);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn id(&self) -> &str {
        "Example"
    }
    #[zbus(property)]
    fn uuid(&self) -> &str {
        self.1
    }
    #[zbus(property)]
    fn connection(&self) -> zbus::fdo::Result<OwnedObjectPath> {
        let state = self.0.lock().unwrap();
        state.readable("Connection")?;
        Ok(path(if state.names_no_profile { "/" } else { PROFILE }))
    }
    #[zbus(property)]
    fn devices(&self) -> Vec<OwnedObjectPath> {
        vec![path(DEVICE)]
    }
    #[zbus(property)]
    fn vpn(&self) -> bool {
        self.0.lock().unwrap().vpn
    }
    #[zbus(property, name = "Type")]
    fn connection_type(&self) -> &str {
        if self.vpn() { "vpn" } else { "802-11-wireless" }
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn state(&self) -> u32 {
        self.0.lock().unwrap().active_state()
    }
}
struct Vpn(Arc<Mutex<State>>);
#[zbus::interface(name = "org.freedesktop.NetworkManager.VPN.Connection")]
impl Vpn {
    #[zbus(property(emits_changed_signal = "false"))]
    fn vpn_state(&self) -> u32 {
        match self.0.lock().unwrap().active_state() {
            2 => 5,
            1 => 3,
            _ => 6,
        }
    }
}

#[test]
fn link_completion_and_status_never_wait_for_internet_probe() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::link_completion_and_status_never_wait_for_internet_probe"
        ),
        || {
            use crate::application::{Application, ConnectOutcome, ConnectRequest};
            let fake = FakeNm::new([Outcome::Connected, Outcome::Connected], false)?;
            let request = ConnectRequest::single(
                crate::model::example_connect_target(false),
                Default::default(),
            );
            for network in ["Wi-Fi network", "saved network"] {
                fake.state.lock().unwrap().current = None;
                let outcome = Application::new(&fake.nm).connect(&request, None, |_| ())?;
                let ConnectOutcome::Succeeded(result) = outcome else {
                    panic!("link did not finish")
                };
                assert_eq!(
                    result.message,
                    format!("Connected to {network} Example via D-Bus")
                );
                assert_eq!(result.connectivity.unwrap().code, 0);
                let activated = result.active_connection.expect("proven activation");
                assert_eq!(activated.path, ACTIVE);
                assert_eq!(activated.uuid, "test-vpn");
                assert!(!result.suggest_open_portal);
            }
            assert_eq!(fake.state.lock().unwrap().deleted, 0);
            assert!(fake.nm.wifi_status()?.active);
            let payloads = crate::daemon_status::refresh_payloads(
                &fake.nm,
                crate::daemon_runtime::SharedPayloadDemand::ALL,
            );
            assert_eq!(payloads.connectivity.unwrap().code, 0);
            assert_eq!(fake.state.lock().unwrap().connectivity_checks, 0);
            // Preserve the explicit diagnostic probe API.
            assert_eq!(Application::new(&fake.nm).connectivity()?.code, 4);
            assert_eq!(fake.state.lock().unwrap().connectivity_checks, 1);
            Ok(())
        },
    )
}

#[test]
fn candidate_retry_is_bounded_and_authentication_failure_is_not_retried() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::candidate_retry_is_bounded_and_authentication_failure_is_not_retried"
        ),
        || {
            use crate::application::{
                Application, ConnectCandidate, ConnectOutcome, ConnectRequest,
            };
            use crate::model::{ConnectFailureReason, NmObjectPath};
            for (script, attempts, reason) in [
                (vec![Outcome::DhcpFailed, Outcome::Connected], 2, None),
                (
                    vec![Outcome::NoSecrets],
                    1,
                    Some(ConnectFailureReason::PasswordUnavailable),
                ),
                (
                    vec![Outcome::DhcpFailed, Outcome::DhcpFailed],
                    2,
                    Some(ConnectFailureReason::DhcpFailed),
                ),
            ] {
                let fake = FakeNm::new(script, false)?;
                let mut target = crate::model::example_connect_target(false);
                target.ap_path = Some(NmObjectPath::parse(AP1.into())?);
                let mut request = ConnectRequest::single(target.clone(), Default::default());
                target.ap_path = Some(NmObjectPath::parse(AP2.into())?);
                let alternate = ConnectCandidate {
                    target,
                    band: Some("2.4 GHz".into()),
                    channel: Some(1),
                    strength: Some(70),
                };
                request.alternatives = vec![alternate.clone(), alternate];
                let outcome = Application::new(&fake.nm).connect(&request, None, |_| ())?;
                let result = match outcome {
                    ConnectOutcome::Succeeded(result) => {
                        assert!(reason.is_none());
                        assert!(result.fallback_used);
                        result
                    }
                    ConnectOutcome::Failed { result, .. } => {
                        assert_eq!(result.reason, reason);
                        result
                    }
                    other => panic!("unexpected outcome: {other:?}"),
                };
                assert_eq!(result.attempts.len(), attempts);
                let state = fake.state.lock().unwrap();
                assert_eq!(
                    state.activations,
                    if attempts == 2 {
                        vec![AP1, AP2]
                    } else {
                        vec![AP1]
                    }
                );
                assert_eq!(state.deleted, attempts - usize::from(reason.is_none()));
            }
            Ok(())
        },
    )
}

#[test]
fn activation_failure_and_early_cancellation_roll_back_hotspot_and_vpn() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::activation_failure_and_early_cancellation_roll_back_hotspot_and_vpn"
        ),
        || {
            use crate::error::{ErrorCode, ErrorOperation, ErrorReport};
            use crate::model::{HotspotSecurity, VpnSelector, WifiBand};
            use crate::nm::HotspotRequest;
            use shelllist_daemon_core::socket::Secret;
            for outcome in [Outcome::DhcpFailed, Outcome::CancelBeforeWait] {
                for vpn in [false, true] {
                    let fake = FakeNm::new([outcome], vpn)?;
                    let cancellation = fake.cancellation();
                    let error = if vpn {
                        fake.nm
                            .activate_vpn(
                                &VpnSelector {
                                    uuid: Some("test-vpn".into()),
                                    path: None,
                                },
                                Duration::from_secs(1),
                                Some(&cancellation),
                            )
                            .unwrap_err()
                    } else {
                        fake.nm
                            .start_hotspot(
                                &HotspotRequest {
                                    ssid: Some("Test".into()),
                                    passphrase: Some(Secret::new("test password".into())),
                                    security: HotspotSecurity::WpaPsk,
                                    band: WifiBand::Auto,
                                    channel: None,
                                    hidden: false,
                                    device: None,
                                },
                                Some(&cancellation),
                            )
                            .unwrap_err()
                    };
                    assert_eq!(
                        ErrorReport::from_error(&error, ErrorOperation::Initialize).code,
                        if outcome == Outcome::CancelBeforeWait {
                            ErrorCode::Cancelled
                        } else {
                            ErrorCode::ActivationFailed
                        }
                    );
                    let state = fake.state.lock().unwrap();
                    assert_eq!(state.deactivated, [ACTIVE]);
                    assert_eq!(
                        state.deleted,
                        usize::from(!vpn),
                        "saved VPN profiles must survive failure"
                    );
                }
            }
            Ok(())
        },
    )
}

/// Bound hangs and isolate real cache/history writes without unsafe process-global
/// environment changes. Never retry a failing child (which could hide flakiness).
pub(crate) fn isolated(name: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
    // A regression must fail, not fall through to the live desktop keyring.
    isolated_at(name, "unix:path=/nonexistent/nm-workflow-bus", run)
}

/// The same with a private bus, which is the session bus and the system bus of the test.
pub(crate) fn isolated_on_bus(
    name: &str,
    run: impl FnOnce(&super::bus::TestBus) -> Result<()>,
) -> Result<()> {
    if is_child(name) {
        return isolated_at(
            name,
            "",
            || run(&super::bus::TestBus::of_the_environment()?),
        );
    }
    let bus = super::bus::TestBus::new()?;
    isolated_at(name, bus.address(), || unreachable!("runs in the child"))
}

/// The same, but the test starts the session bus and the system bus itself, at the addresses
/// of the environment, and can do so again after they have ended.
pub(crate) fn isolated_with_buses(name: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
    if is_child(name) {
        return isolated_at(name, "", run);
    }
    let folder = tempfile::tempdir()?;
    let address = |bus| format!("unix:path={}/{bus}", folder.path().display());
    let buses = [&*address("session"), &*address("system")];
    isolated_between(name, buses, || unreachable!("runs in the child"))
}

fn short(name: &str) -> &str {
    name.strip_prefix(concat!(env!("CARGO_CRATE_NAME"), "::"))
        .unwrap_or(name)
}

fn is_child(name: &str) -> bool {
    std::env::var("NM_WORKFLOW_TEST").as_deref() == Ok(short(name))
}

fn isolated_at(name: &str, bus: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
    isolated_between(name, [bus, bus], run)
}

fn isolated_between(
    name: &str,
    [session, system]: [&str; 2],
    run: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let child = is_child(name);
    let name = short(name);
    if child {
        let runtime = tokio::runtime::Runtime::new()?;
        let _entered = runtime.enter();
        run()?;
        std::fs::write(std::env::var("NM_WORKFLOW_COMPLETED")?, "ok")?;
        return Ok(());
    }
    // Short, because a socket path in it has room for 107 bytes, and private, as
    // the socket requires of its runtime folder.
    let directory = tempfile::Builder::new()
        .prefix("nm-workflow-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()?
        .keep();
    let completed = directory.join("completed");
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .process_group(0)
        .args(["--exact", name, "--include-ignored", "--nocapture"])
        .env("NM_WORKFLOW_TEST", name)
        .env("NM_WORKFLOW_COMPLETED", &completed)
        // Keep fixtures runnable on small builders and expose dispatch-startup
        // races that extra worker threads can otherwise conceal.
        .env("TOKIO_WORKER_THREADS", "1")
        .env("XDG_RUNTIME_DIR", &directory)
        .env("XDG_STATE_HOME", &directory)
        .env("DBUS_SESSION_BUS_ADDRESS", session)
        .env("DBUS_SYSTEM_BUS_ADDRESS", system)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(45);
    let result = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            // This private group is ours and its leader has NOT been reaped.
            // Include private buses/native Qt probes, not just the test parent.
            let pid =
                rustix::process::Pid::from_raw(child.id() as i32).context("workflow child pid")?;
            rustix::process::kill_process_group(pid, rustix::process::Signal::KILL)?;
            child.wait()?;
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let completed = completed.is_file();
    std::fs::remove_dir_all(directory)?;
    let status =
        result.ok_or_else(|| anyhow::anyhow!("workflow child timed out after 45s: {name}"))?;
    anyhow::ensure!(
        status.success(),
        "workflow child exited with {status}: {name}"
    );
    anyhow::ensure!(
        completed,
        "workflow child did not complete the test body: {name}"
    );
    Ok(())
}
