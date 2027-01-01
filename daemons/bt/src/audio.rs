use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Once,
    time::Duration,
};

use anyhow::{Context, Result};
use bt_api::audio::{EndpointKind, EndpointState, ProfileMode};
use pipewire as pw;
use pw::{
    device::Device,
    metadata::Metadata,
    node::{Node, NodeState},
    proxy::Listener,
    registry::RegistryRc,
    spa::utils::dict::DictRef,
    types::ObjectType,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod profile;
mod route;
mod wait;
use profile::parse_profile;
pub use profile::set_profile;
pub use route::set_default_node;
use wait::Completion;

const OPERATION_TIMEOUT: Duration = Duration::from_secs(8);

/// Derive a stable profile identifier scoped to an opaque Bluetooth device key.
pub fn profile_key(device_key: &str, profile_name: &str) -> String {
    opaque_audio_key("profile", device_key, profile_name)
}

/// Derive a stable identifier of a node, scoped to an opaque Bluetooth device key.
fn endpoint_key(device_key: &str, kind: &str, node_name: &str) -> String {
    opaque_audio_key("endpoint", device_key, &format!("{kind}:{node_name}"))
}

fn opaque_audio_key(kind: &str, device_key: &str, value: &str) -> String {
    let digest = Sha256::digest(format!("{device_key}:{value}").as_bytes());
    format!("audio-{kind}-{}", hex::encode(&digest[..12]))
}

macro_rules! bind_or_return {
    ($registry:expr, $global:expr, $kind:ty) => {
        match $registry.bind::<$kind, _>($global) {
            Ok(proxy) => proxy,
            Err(error) => {
                tracing::warn!(id = $global.id, %error, kind = stringify!($kind), "could not bind PipeWire object");
                return;
            }
        }
    };
}

#[derive(Debug, Clone)]
/// A probed Bluetooth PipeWire device and its profiles/endpoints.
/// Transport addresses are internal; the daemon maps them to opaque keys for clients.
pub struct AudioDevice {
    pub pipewire_id: u32,
    pub serial: Option<u64>,
    pub address: String,
    pub adapter: String,
    pub name: String,
    pub active_profile: Option<u32>,
    pub profiles: Vec<AudioProfile>,
    /// Public logical nodes, never internal per-component transport nodes.
    pub endpoints: Vec<AudioEndpoint>,
    pub internal_endpoints: Vec<AudioEndpoint>,
}

#[derive(Debug, Clone)]
/// Current PipeWire node lifecycle state and default-route status.
pub struct AudioEndpoint {
    pub pipewire_id: u32,
    pub serial: Option<u64>,
    pub name: String,
    pub kind: EndpointKind,
    pub state: EndpointState,
    pub is_default: bool,
    pub codec: Option<String>,
    pub priority: i32,
    pub internal: bool,
}

impl AudioEndpoint {
    /// Stable opaque identity for this logical endpoint, scoped to its Bluetooth device.
    pub fn key(&self, device_key: &str) -> String {
        let kind = match self.kind {
            EndpointKind::Sink => "sink",
            EndpointKind::Source => "source",
        };
        endpoint_key(device_key, kind, &self.name)
    }
}

#[derive(Debug, Clone)]
/// PipeWire profile metadata, including availability, selection index and codec.
pub struct AudioProfile {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub available: bool,
    pub priority: i32,
    pub mode: ProfileMode,
    pub codec: Option<String>,
}

impl AudioDevice {
    /// The one that the sound of the device uses, unless somebody names another.
    fn first(&self, kind: EndpointKind) -> Option<&AudioEndpoint> {
        self.endpoints.iter().find(|node| node.kind == kind)
    }

    pub(crate) fn available_profile(&self, device_key: &str, key: &str) -> Option<&AudioProfile> {
        self.profiles
            .iter()
            .find(|profile| profile.available && profile_key(device_key, &profile.name) == key)
    }
}

pub(crate) struct PolicyRequest {
    pub device_key: String,
    pub adapter: String,
    pub address: String,
    pub preferred_profile_key: Option<String>,
    pub switch_output: bool,
}

#[derive(Debug)]
pub(crate) struct PolicyMutationFailed;

impl std::fmt::Display for PolicyMutationFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("audio policy write failed or is uncertain; do not automatically replay")
    }
}

impl std::error::Error for PolicyMutationFailed {}

impl PolicyRequest {
    pub(crate) fn apply(&self) -> Result<()> {
        let device = probe()?
            .into_iter()
            .find(|device| {
                device.adapter == self.adapter && device.address.eq_ignore_ascii_case(&self.address)
            })
            .context("Bluetooth audio card is not ready")?;
        if let Some(profile) = self.preferred_profile(&device)? {
            set_profile(&device, profile).context(PolicyMutationFailed)?;
        }
        if self.switch_output {
            route::set_default_sink(&self.adapter, &self.address).context(PolicyMutationFailed)?;
        }
        Ok(())
    }

    fn preferred_profile(&self, device: &AudioDevice) -> Result<Option<u32>> {
        let Some(key) = &self.preferred_profile_key else {
            return Ok(None);
        };
        let profile = device
            .available_profile(&self.device_key, key)
            .context("preferred Bluetooth audio profile is unavailable")?;
        Ok((device.active_profile != Some(profile.index)).then_some(profile.index))
    }
}

// Drop listeners before their proxies, including Rc proxies whose callbacks use Weak.
struct RetainedObject {
    _listener: Box<dyn Listener>,
    _proxy: Box<dyn std::any::Any>,
}

#[derive(Default)]
struct Objects {
    retained: HashMap<u32, RetainedObject>,
}

impl Objects {
    fn retain(&mut self, id: u32, proxy: impl std::any::Any, listener: impl Listener + 'static) {
        self.retained.insert(
            id,
            RetainedObject {
                _listener: Box::new(listener),
                _proxy: Box::new(proxy),
            },
        );
    }

    fn remove(&mut self, id: u32) {
        self.retained.remove(&id);
    }
}

#[derive(Default)]
struct Defaults {
    sink: String,
    source: String,
}

type DeviceEndpoints = HashMap<u32, AudioEndpoint>;

type Global<'a> = pw::registry::GlobalObject<&'a DictRef>;
type ChangeCallback = std::sync::Arc<dyn Fn() + Send + Sync>;

fn initialize() {
    static INITIALIZE: Once = Once::new();
    INITIALIZE.call_once(pw::init);
}

fn monitor_relevant(global: &Global<'_>) -> bool {
    match global.type_ {
        ObjectType::Device => global
            .props
            .is_some_and(|properties| properties.get("device.api") == Some("bluez5")),
        ObjectType::Node => global.props.is_some_and(|properties| {
            properties.get("device.api") == Some("bluez5")
                || properties
                    .get("node.name")
                    .is_some_and(|name| name.starts_with("bluez_"))
        }),
        ObjectType::Metadata => global
            .props
            .is_some_and(|properties| properties.get("metadata.name") == Some("default")),
        _ => false,
    }
}

fn bind_monitor_object(
    registry: &RegistryRc,
    global: &Global<'_>,
    objects: &Rc<RefCell<Objects>>,
    event: ChangeCallback,
) -> Result<()> {
    match global.type_ {
        ObjectType::Device => {
            let device = registry
                .bind::<Device, _>(global)
                .context("bind PipeWire Bluetooth monitor device")?;
            let info_event = std::sync::Arc::clone(&event);
            let listener = device
                .add_listener_local()
                .info(move |_| info_event())
                .param(move |_, _, _, _, _| event())
                .register();
            device.subscribe_params(&[
                pw::spa::param::ParamType::Profile,
                pw::spa::param::ParamType::EnumProfile,
            ]);
            objects.borrow_mut().retain(global.id, device, listener);
        }
        ObjectType::Node => {
            let node = registry
                .bind::<Node, _>(global)
                .context("bind PipeWire Bluetooth monitor node")?;
            let listener = node.add_listener_local().info(move |_| event()).register();
            objects.borrow_mut().retain(global.id, node, listener);
        }
        ObjectType::Metadata => {
            let metadata = registry
                .bind::<Metadata, _>(global)
                .context("bind PipeWire default metadata monitor")?;
            let listener = metadata
                .add_listener_local()
                .property(move |_, _, _, _| {
                    event();
                    0
                })
                .register();
            objects.borrow_mut().retain(global.id, metadata, listener);
        }
        _ => {}
    }
    Ok(())
}

/// Ends [`monitor`] from another thread.
#[derive(Default)]
pub struct MonitorStop {
    state: std::sync::Mutex<Stopping>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct Stopping {
    requested: bool,
    /// Wakes the loop that runs now.
    running: Option<pw::channel::Sender<()>>,
}

impl MonitorStop {
    fn state(&self) -> std::sync::MutexGuard<'_, Stopping> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn request(&self) {
        let mut state = self.state();
        state.requested = true;
        if let Some(running) = state.running.take() {
            let _ = running.send(());
        }
        self.changed.notify_all();
    }

    /// Waits for the request, but no longer than `limit`, and says whether it was made.
    pub fn requested_within(&self, limit: Duration) -> bool {
        self.changed
            .wait_timeout_while(self.state(), limit, |state| !state.requested)
            .unwrap_or_else(|p| p.into_inner())
            .0
            .requested
    }

    /// False if the request was made already.
    fn wakes(&self, running: pw::channel::Sender<()>) -> bool {
        let mut state = self.state();
        state.running = Some(running);
        !state.requested
    }
}

/// Run the blocking PipeWire change monitor until its connection ends or `stop` is
/// requested. Invoke on a dedicated thread; callbacks should return promptly.
pub fn monitor(on_change: ChangeCallback, stop: &MonitorStop) -> Result<()> {
    let PipewireSession {
        main_loop,
        core,
        registry,
    } = pipewire_session()?;
    // A disconnected PipeWire core does not stop MainLoop by itself. Without
    // this listener the outer retry loop can never build a fresh connection.
    let failed = Rc::new(RefCell::new(None::<String>));
    let error_state = Rc::clone(&failed);
    let error_loop = main_loop.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _, result, message| {
            if id == pw::core::PW_ID_CORE {
                *error_state.borrow_mut() =
                    Some(format!("PipeWire core disconnected ({result}): {message}"));
                error_loop.quit();
            } else {
                tracing::warn!(id, result, message, "PipeWire monitor object error");
            }
        })
        .register();
    let registry_weak = registry.downgrade();
    let objects = Rc::new(RefCell::new(Objects::default()));
    let objects_for_registry = Rc::clone(&objects);
    let relevant_ids = Rc::new(RefCell::new(HashSet::new()));
    let relevant_for_global = Rc::clone(&relevant_ids);
    let changes_for_global = std::sync::Arc::clone(&on_change);
    let _listener = registry
        .add_listener_local()
        .global(move |global| {
            if !monitor_relevant(global) {
                return;
            }
            tracing::debug!(id = global.id, object_type = ?global.type_, "PipeWire Bluetooth object added");
            relevant_for_global.borrow_mut().insert(global.id);
            changes_for_global();
            let Some(registry) = registry_weak.upgrade() else {
                tracing::warn!(id = global.id, "PipeWire registry disappeared while binding object");
                return;
            };
            if let Err(error) = bind_monitor_object(
                &registry,
                global,
                &objects_for_registry,
                std::sync::Arc::clone(&changes_for_global),
            ) {
                tracing::warn!(id = global.id, error = %error, error_chain = %format!("{error:#}"), "could not monitor PipeWire Bluetooth object");
            }
        })
        .global_remove(move |id| {
            if relevant_ids.borrow_mut().remove(&id) {
                objects.borrow_mut().remove(id);
                tracing::debug!(id, "PipeWire Bluetooth object removed");
                on_change();
            }
        })
        .register();
    let (sender, receiver) = pw::channel::channel();
    let stopped_loop = main_loop.clone();
    let _stop = receiver.attach(main_loop.loop_(), move |()| stopped_loop.quit());
    if !stop.wakes(sender) {
        return Ok(());
    }
    main_loop.run();
    anyhow::bail!(
        failed
            .borrow_mut()
            .take()
            .unwrap_or_else(|| "PipeWire monitor loop ended".into())
    )
}

/// Probe Bluetooth PipeWire objects using bounded synchronization round trips.
/// This is blocking I/O and should not run on a Tokio worker thread.
pub fn probe() -> Result<Vec<AudioDevice>> {
    let session = pipewire_session()?;
    let registry_weak = session.registry.downgrade();
    let state = ProbeState::default();
    let state_for_registry = state.clone();
    let state_for_removal = state.clone();
    let _registry_listener = session
        .registry
        .add_listener_local()
        .global(move |global| {
            if let Some(registry) = registry_weak.upgrade() {
                state_for_registry.bind_global(&registry, global);
            }
        })
        .global_remove(move |id| state_for_removal.remove(id))
        .register();
    session.settle()?;
    Ok(state.finish())
}

/// Only transport identity crosses into callbacks, not a cloned device snapshot.
struct DeviceIdentity {
    id: u32,
    serial: Option<u64>,
    adapter: String,
    address: String,
}

impl From<&AudioDevice> for DeviceIdentity {
    fn from(device: &AudioDevice) -> Self {
        Self {
            id: device.pipewire_id,
            serial: device.serial,
            adapter: device.adapter.clone(),
            address: device.address.clone(),
        }
    }
}

struct PipewireSession {
    main_loop: pw::main_loop::MainLoopRc,
    core: pw::core::CoreRc,
    registry: RegistryRc,
}

impl PipewireSession {
    fn settle(&self) -> Result<()> {
        // First discover/bind globals, then receive their parameters or confirm writes.
        pipewire_roundtrip(&self.main_loop, &self.core)?;
        pipewire_roundtrip(&self.main_loop, &self.core)
    }
}

fn pipewire_session() -> Result<PipewireSession> {
    initialize();
    let main_loop = pw::main_loop::MainLoopRc::new(None).context("create PipeWire main loop")?;
    let context =
        pw::context::ContextRc::new(&main_loop, None).context("create PipeWire context")?;
    let core = context.connect_rc(None).context("connect to PipeWire")?;
    let registry = core.get_registry_rc().context("open PipeWire registry")?;
    Ok(PipewireSession {
        main_loop,
        core,
        registry,
    })
}

fn pipewire_roundtrip(
    main_loop: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
) -> Result<()> {
    let completion = Completion::new(main_loop);
    let _errors = completion.watch_core(core);
    let pending = core.sync(0).context("start PipeWire synchronization")?;
    let done_for_listener = completion.clone();
    let _listener = core
        .add_listener_local()
        .done(move |id, sequence| {
            if id == pw::core::PW_ID_CORE && sequence == pending {
                done_for_listener.succeed();
            }
        })
        .register();
    if !completion.wait(Duration::from_secs(3))? {
        anyhow::bail!("PipeWire synchronization timed out");
    }
    Ok(())
}

#[derive(Clone, Default)]
struct ProbeState {
    devices: Rc<RefCell<HashMap<u32, AudioDevice>>>,
    endpoints: Rc<RefCell<HashMap<u32, DeviceEndpoints>>>,
    defaults: Rc<RefCell<Defaults>>,
    objects: Rc<RefCell<Objects>>,
}

impl ProbeState {
    fn bind_global(&self, registry: &RegistryRc, global: &Global<'_>) {
        let Some(properties) = global.props else {
            return;
        };
        match global.type_ {
            ObjectType::Device if properties.get("device.api") == Some("bluez5") => {
                self.bind_device(registry, global, properties);
            }
            ObjectType::Node => self.bind_node(registry, global, properties),
            ObjectType::Metadata if properties.get("metadata.name") == Some("default") => {
                self.bind_metadata(registry, global);
            }
            _ => {}
        }
    }

    fn bind_device(&self, registry: &RegistryRc, global: &Global<'_>, properties: &DictRef) {
        let device = bind_or_return!(registry, global, Device);
        self.devices.borrow_mut().insert(
            global.id,
            AudioDevice {
                pipewire_id: global.id,
                serial: properties
                    .get("object.serial")
                    .and_then(|value| value.parse().ok()),
                address: properties
                    .get("api.bluez5.address")
                    .unwrap_or_default()
                    .to_string(),
                adapter: properties
                    .get("api.bluez5.path")
                    .and_then(adapter_from_bluez_path)
                    .unwrap_or_default(),
                name: properties
                    .get("device.description")
                    .or_else(|| properties.get("device.alias"))
                    .unwrap_or("Bluetooth audio device")
                    .to_string(),
                active_profile: None,
                profiles: Vec::new(),
                endpoints: Vec::new(),
                internal_endpoints: Vec::new(),
            },
        );
        let devices_for_info = Rc::clone(&self.devices);
        let devices_for_params = Rc::clone(&self.devices);
        let device_id = global.id;
        let listener = device
            .add_listener_local()
            .info(move |info| {
                let Some(properties) = info.props() else {
                    return;
                };
                let mut devices = devices_for_info.borrow_mut();
                let Some(audio_device) = devices.get_mut(&device_id) else {
                    return;
                };
                update_device_properties(audio_device, properties);
            })
            .param(move |_sequence, parameter, _index, _next, pod| {
                let Some(profile) = pod.and_then(parse_profile) else {
                    return;
                };
                let mut devices = devices_for_params.borrow_mut();
                let Some(audio_device) = devices.get_mut(&device_id) else {
                    return;
                };
                update_profile(audio_device, parameter, profile);
            })
            .register();
        device.enum_params(1, Some(pw::spa::param::ParamType::EnumProfile), 0, u32::MAX);
        device.enum_params(2, Some(pw::spa::param::ParamType::Profile), 0, 1);
        self.objects
            .borrow_mut()
            .retain(global.id, device, listener);
    }

    fn bind_node(&self, registry: &RegistryRc, global: &Global<'_>, properties: &DictRef) {
        let Some(device_id) = properties
            .get("device.id")
            .and_then(|value| value.parse::<u32>().ok())
        else {
            return;
        };
        let Some(kind) = endpoint_kind(properties.get("media.class")) else {
            return;
        };
        let mut endpoint = AudioEndpoint {
            pipewire_id: global.id,
            serial: properties
                .get("object.serial")
                .and_then(|value| value.parse().ok()),
            name: properties.get("node.name").unwrap_or_default().to_string(),
            kind,
            state: EndpointState::Creating,
            is_default: false,
            codec: None,
            priority: 0,
            internal: false,
        };
        update_endpoint_properties(&mut endpoint, properties);
        self.endpoints
            .borrow_mut()
            .entry(device_id)
            .or_default()
            .insert(global.id, endpoint);
        let node = bind_or_return!(registry, global, Node);
        let endpoints_for_info = Rc::clone(&self.endpoints);
        let node_id = global.id;
        let listener = node
            .add_listener_local()
            .info(move |info| {
                let mut endpoints = endpoints_for_info.borrow_mut();
                let Some(endpoint) = endpoints
                    .get_mut(&device_id)
                    .and_then(|device| device.get_mut(&node_id))
                else {
                    return;
                };
                endpoint.state = node_state(info.state());
                if let Some(properties) = info.props() {
                    update_endpoint_properties(endpoint, properties);
                }
            })
            .register();
        self.objects.borrow_mut().retain(global.id, node, listener);
    }

    fn bind_metadata(&self, registry: &RegistryRc, global: &Global<'_>) {
        let metadata = bind_or_return!(registry, global, Metadata);
        let defaults_for_events = Rc::clone(&self.defaults);
        let listener = metadata
            .add_listener_local()
            .property(move |subject, key, _type, value| {
                if subject == 0 {
                    match key {
                        Some(key) => update_default(
                            &mut defaults_for_events.borrow_mut(),
                            key,
                            value.and_then(default_node_name).unwrap_or_default(),
                        ),
                        None => *defaults_for_events.borrow_mut() = Defaults::default(),
                    }
                }
                0
            })
            .register();
        self.objects
            .borrow_mut()
            .retain(global.id, metadata, listener);
    }

    fn remove(&self, id: u32) {
        self.devices.borrow_mut().remove(&id);
        let mut endpoints = self.endpoints.borrow_mut();
        endpoints.remove(&id);
        for device in endpoints.values_mut() {
            device.remove(&id);
        }
        self.objects.borrow_mut().remove(id);
    }

    fn finish(&self) -> Vec<AudioDevice> {
        finalize_devices(
            self.devices
                .borrow_mut()
                .drain()
                .map(|(_, device)| device)
                .collect(),
            &mut self.endpoints.borrow_mut(),
            &self.defaults.borrow(),
        )
    }
}

fn object_matches(global: &Global<'_>, id: u32, serial: Option<u64>) -> bool {
    global.id == id
        && serial.is_some()
        && global
            .props
            .and_then(|props| props.get("object.serial"))
            .and_then(|value| value.parse::<u64>().ok())
            == serial
}

/// The properties that an `info` event brings. A device that changed in another way sends an
/// empty list of them, which says nothing of which device it is.
fn told(properties: Option<&DictRef>) -> Option<&DictRef> {
    properties.filter(|properties| properties.iter().next().is_some())
}

fn device_properties_match(adapter: &str, address: &str, properties: &DictRef) -> bool {
    properties
        .get("api.bluez5.address")
        .is_some_and(|value| value.eq_ignore_ascii_case(address))
        && properties
            .get("api.bluez5.path")
            .and_then(adapter_from_bluez_path)
            .as_deref()
            == Some(adapter)
}

fn update_endpoint_properties(endpoint: &mut AudioEndpoint, properties: &DictRef) {
    if let Some(value) = properties.get("api.bluez5.codec") {
        endpoint.codec = profile::codec_name(value);
    }
    if let Some(value) = properties.get("api.bluez5.internal") {
        endpoint.internal = matches!(value, "true" | "1");
    }
    if let Some(priority) = properties
        .get("priority.session")
        .and_then(|value| value.parse().ok())
    {
        endpoint.priority = priority;
    }
}

fn update_device_properties(device: &mut AudioDevice, properties: &DictRef) {
    if let Some(address) = properties.get("api.bluez5.address") {
        device.address = address.to_string();
    }
    if let Some(path) = properties.get("api.bluez5.path") {
        device.adapter = adapter_from_bluez_path(path).unwrap_or_default();
    }
    if let Some(name) = properties
        .get("device.description")
        .or_else(|| properties.get("device.alias"))
    {
        device.name = name.to_string();
    }
}

fn update_profile(
    device: &mut AudioDevice,
    parameter: pw::spa::param::ParamType,
    profile: AudioProfile,
) {
    if parameter == pw::spa::param::ParamType::Profile {
        device.active_profile = Some(profile.index);
    } else if parameter == pw::spa::param::ParamType::EnumProfile
        && !device
            .profiles
            .iter()
            .any(|item| item.index == profile.index)
    {
        device.profiles.push(profile);
    }
}

fn update_default(defaults: &mut Defaults, key: &str, value: String) {
    match key {
        "default.audio.sink" => defaults.sink = value,
        "default.audio.source" => defaults.source = value,
        _ => {}
    }
}

fn finalize_devices(
    mut devices: Vec<AudioDevice>,
    endpoints: &mut HashMap<u32, DeviceEndpoints>,
    defaults: &Defaults,
) -> Vec<AudioDevice> {
    for device in &mut devices {
        if let Some(nodes) = endpoints.remove(&device.pipewire_id) {
            (device.internal_endpoints, device.endpoints) =
                nodes.into_values().partition(|node| node.internal);
        }
        device.finalize(defaults);
    }
    devices.sort_by_cached_key(|device| (device.name.to_lowercase(), device.pipewire_id));
    devices
}

impl AudioDevice {
    fn finalize(&mut self, defaults: &Defaults) {
        self.profiles
            .sort_by_key(|profile| (std::cmp::Reverse(profile.priority), profile.index));
        for endpoint in &mut self.endpoints {
            endpoint.is_default = endpoint.name
                == match endpoint.kind {
                    EndpointKind::Sink => &defaults.sink,
                    EndpointKind::Source => &defaults.source,
                }
                .as_str();
        }
        // The ID breaks ties even when PipeWire publishes duplicate node names.
        self.endpoints.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| b.priority.cmp(&a.priority))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.pipewire_id.cmp(&b.pipewire_id))
        });
        if let Some(codec) = common_codec(&self.endpoints)
            && let Some(active) = self
                .profiles
                .iter_mut()
                .find(|profile| Some(profile.index) == self.active_profile)
        {
            active.codec = Some(codec.to_owned());
        }
    }
}

// Unknown readings do not disagree; only a single known codec can refine a profile.
fn common_codec(endpoints: &[AudioEndpoint]) -> Option<&str> {
    let mut codecs = endpoints.iter().filter_map(|node| node.codec.as_deref());
    let first = codecs.next()?;
    codecs.all(|codec| codec == first).then_some(first)
}

fn endpoint_kind(media_class: Option<&str>) -> Option<EndpointKind> {
    match media_class {
        Some("Audio/Sink") => Some(EndpointKind::Sink),
        Some("Audio/Source") => Some(EndpointKind::Source),
        _ => None,
    }
}

fn node_state(state: NodeState<'_>) -> EndpointState {
    match state {
        NodeState::Error(_) => EndpointState::Error,
        NodeState::Creating => EndpointState::Creating,
        NodeState::Suspended => EndpointState::Suspended,
        NodeState::Idle => EndpointState::Idle,
        NodeState::Running => EndpointState::Running,
    }
}

/// The value of the default nodes in the metadata of PipeWire.
#[derive(Serialize, Deserialize)]
struct DefaultNode<'a> {
    name: std::borrow::Cow<'a, str>,
}

#[expect(
    clippy::disallowed_methods,
    reason = "PipeWire has its default nodes in JSON (Spa:String:JSON)"
)]
fn default_node_name(value: &str) -> Option<String> {
    let node: DefaultNode<'_> = serde_json::from_str(value).ok()?;
    Some(node.name.into_owned())
}

#[expect(
    clippy::disallowed_methods,
    reason = "PipeWire takes its default nodes in JSON (Spa:String:JSON)"
)]
fn default_node(name: &str) -> Result<String> {
    let name = name.into();
    serde_json::to_string(&DefaultNode { name }).context("write the name of a PipeWire node")
}

fn adapter_from_bluez_path(path: &str) -> Option<String> {
    path.split('/')
        .find(|part| part.starts_with("hci"))
        .map(str::to_string)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use super::{AudioDevice, AudioEndpoint, AudioProfile, Defaults, finalize_devices};

    fn endpoint(id: u32, name: &str) -> AudioEndpoint {
        AudioEndpoint {
            pipewire_id: id,
            serial: Some(u64::from(id) * 10),
            name: name.into(),
            kind: super::EndpointKind::Sink,
            state: super::EndpointState::Running,
            is_default: false,
            codec: Some("lc3".into()),
            priority: 0,
            internal: false,
        }
    }

    #[test]
    fn logical_endpoints_survive_multiple_nodes_and_internal_nodes_are_not_routable() {
        let mut device = audio_device();
        device.active_profile = Some(2);
        device.profiles.push(audio_profile(2, 100));
        let mut internal = endpoint(12, "transport");
        internal.internal = true;
        internal.priority = 9999;
        internal.codec = Some("internal-only".into());
        let mut second = endpoint(11, "second");
        second.priority = 100;
        let mut endpoints = HashMap::from([(
            7,
            HashMap::from([(10, endpoint(10, "first")), (11, second), (12, internal)]),
        )]);
        let mut result = finalize_devices(
            vec![device],
            &mut endpoints,
            &Defaults {
                sink: "first".into(),
                source: String::new(),
            },
        );
        let mut device = result.pop().unwrap();
        assert_eq!(device.endpoints.len(), 2);
        assert_eq!(device.internal_endpoints.len(), 1);
        assert_eq!(
            device.first(super::EndpointKind::Sink).unwrap().name,
            "first"
        );
        assert_eq!(device.profiles[0].codec.as_deref(), Some("lc3"));
        assert_ne!(
            device.endpoints[0].key("peer"),
            device.endpoints[1].key("peer")
        );
        let state = super::ProbeState::default();
        state.endpoints.borrow_mut().insert(
            7,
            device
                .endpoints
                .drain(..)
                .map(|node| (node.pipewire_id, node))
                .collect(),
        );
        state.devices.borrow_mut().insert(7, device);
        state.remove(10);
        assert_eq!(state.endpoints.borrow()[&7].len(), 1);
        state.remove(7);
        assert!(state.devices.borrow().is_empty() && state.endpoints.borrow().is_empty());
    }

    #[test]
    fn finalization_is_deterministic_and_only_refines_unambiguous_active_codecs() {
        for (codecs, active, expected) in [
            ([None, None, None], Some(2), "configured"),
            ([Some("lc3"), None, Some("lc3")], Some(2), "lc3"),
            ([Some("lc3"), Some("aac"), None], Some(2), "configured"),
            ([Some("lc3"), None, None], None, "configured"),
            ([Some("lc3"), None, None], Some(999), "configured"),
        ] {
            let mut device = audio_device();
            device.active_profile = active;
            device.profiles = vec![audio_profile(2, 10), audio_profile(1, 10)];
            device.profiles[0].codec = Some("configured".into());
            device.endpoints = codecs
                .into_iter()
                .enumerate()
                .map(|(id, codec)| {
                    let mut node = endpoint(id as u32, "same-name");
                    node.codec = codec.map(Into::into);
                    node.kind = [
                        super::EndpointKind::Sink,
                        super::EndpointKind::Sink,
                        super::EndpointKind::Source,
                    ][id];
                    node
                })
                .collect();
            let defaults = Defaults {
                sink: "same-name".into(),
                source: String::new(),
            };
            device.finalize(&defaults);
            device.endpoints.reverse();
            device.finalize(&defaults);
            assert_eq!(
                device.profiles.iter().map(|p| p.index).collect::<Vec<_>>(),
                [1, 2]
            );
            assert_eq!(device.profiles[1].codec.as_deref(), Some(expected));
            assert_eq!(
                device.first(super::EndpointKind::Sink).unwrap().pipewire_id,
                0
            );
            assert!(device.first(super::EndpointKind::Sink).unwrap().is_default);
            assert_eq!(
                device
                    .first(super::EndpointKind::Source)
                    .unwrap()
                    .pipewire_id,
                2
            );
            assert!(
                !device
                    .first(super::EndpointKind::Source)
                    .unwrap()
                    .is_default
            );
        }
        let mut first = audio_device();
        first.pipewire_id = 1;
        let ordered = finalize_devices(
            vec![audio_device(), first],
            &mut HashMap::new(),
            &Defaults::default(),
        );
        assert_eq!(
            ordered
                .iter()
                .map(|device| device.pipewire_id)
                .collect::<Vec<_>>(),
            [1, 7]
        );
        assert!(ordered.iter().all(|device| device.endpoints.is_empty()));
    }

    #[test]
    fn object_serials_reject_reused_ids_and_properties_preserve_structured_codecs() {
        super::initialize();
        let props = pipewire::properties::properties! {
            "object.serial" => "70",
            "api.bluez5.address" => "AA:BB:CC:DD:EE:FF",
            "api.bluez5.path" => "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_FF",
            "api.bluez5.codec" => "lc3",
            "api.bluez5.internal" => "true",
            "priority.session" => "100",
        };
        let global = pipewire::registry::GlobalObject {
            id: 7,
            permissions: pipewire::permissions::PermissionFlags::empty(),
            type_: pipewire::types::ObjectType::Device,
            version: 1,
            props: Some(props.dict()),
        };
        assert!(super::device_properties_match(
            "hci1",
            "aa:bb:cc:dd:ee:ff",
            props.dict()
        ));
        assert!(!super::device_properties_match(
            "hci0",
            "AA:BB:CC:DD:EE:FF",
            props.dict()
        ));
        assert!(!super::device_properties_match(
            "hci1",
            "00:00:00:00:00:00",
            props.dict()
        ));
        assert!(super::object_matches(&global, 7, Some(70)));
        assert!(!super::object_matches(&global, 7, Some(69)));
        assert!(!super::object_matches(&global, 8, Some(70)));
        assert!(!super::object_matches(&global, 7, None));
        let mut node = endpoint(10, "logical");
        super::update_endpoint_properties(&mut node, props.dict());
        assert!(node.internal);
        assert_eq!(node.codec.as_deref(), Some("lc3"));
        assert_eq!(node.priority, 100);
    }

    pub(crate) fn audio_device() -> AudioDevice {
        AudioDevice {
            pipewire_id: 7,
            serial: Some(70),
            address: "AA:BB:CC:DD:EE:FF".into(),
            adapter: "hci0".into(),
            name: "Headset".into(),
            active_profile: None,
            profiles: vec![],
            endpoints: vec![],
            internal_endpoints: vec![],
        }
    }

    fn audio_profile(index: u32, priority: i32) -> AudioProfile {
        AudioProfile {
            index,
            name: "a2dp-sink".into(),
            description: "High Fidelity".into(),
            available: true,
            priority,
            mode: super::ProfileMode::HighFidelity,
            codec: None,
        }
    }
}
