//! Default-route writes confirmed through PipeWire's configured and effective defaults.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anyhow::{Context, Result};
use bt_api::audio::DefaultRouteOutcome;
use pw::{device::Device, metadata::Metadata, spa::utils::dict::DictRef, types::ObjectType};

use super::{
    AudioDevice, AudioEndpoint, Completion, DeviceIdentity, EndpointKind, Global,
    OPERATION_TIMEOUT, Objects, RegistryRc, default_node, default_node_name,
    device_properties_match, endpoint_kind, object_matches, pipewire_session, probe, pw, told,
};

/// Make this Bluetooth device's sink the PipeWire default; performs blocking I/O.
pub(super) fn set_default_sink(adapter: &str, address: &str) -> Result<DefaultRouteOutcome> {
    let devices = probe()?;
    let device = devices
        .iter()
        .find(|device| device.adapter == adapter && device.address.eq_ignore_ascii_case(address))
        .context("Bluetooth audio device is unavailable")?;
    let endpoint = device
        .first(EndpointKind::Sink)
        .context("requested Bluetooth audio endpoint is unavailable")?;
    if endpoint.name.is_empty() {
        anyhow::bail!("requested Bluetooth audio endpoint has no PipeWire node name");
    }
    set_default_node(device, endpoint)
}

fn confirmed(outcome: DefaultRouteOutcome, written: bool) -> bool {
    written && outcome.configured && outcome.effective
}

/// Takes in that the property `key` changed to `value`; without a key, all are gone.
fn observe(
    outcome: &mut DefaultRouteOutcome,
    kind: EndpointKind,
    expected: &str,
    key: Option<&str>,
    value: Option<&str>,
) {
    let matches = value.and_then(default_node_name).as_deref() == Some(expected);
    match key {
        Some(key) if key == configured_default_key(kind) => outcome.configured = matches,
        Some(key) if key == effective_default_key(kind) => outcome.effective = matches,
        None => *outcome = DefaultRouteOutcome::default(),
        _ => {}
    }
}

struct RouteChange {
    device: DeviceIdentity,
    node_id: u32,
    node_serial: Option<u64>,
    name: String,
    kind: EndpointKind,
    completion: Completion,
    outcome: RefCell<DefaultRouteOutcome>,
    device_seen: Cell<bool>,
    node_seen: Cell<bool>,
    written: Cell<bool>,
    metadata_id: Cell<Option<u32>>,
    metadata: RefCell<Option<Rc<Metadata>>>,
}

impl RouteChange {
    /// When nothing more is waited for. What is configured and has no effect is a result too:
    /// the session may want something else.
    fn came_to(&self) -> Result<DefaultRouteOutcome> {
        let outcome = *self.outcome.borrow();
        anyhow::ensure!(
            self.written.get() && outcome.configured,
            "PipeWire did not confirm the requested default before the deadline (target may have disappeared)"
        );
        Ok(outcome)
    }

    fn confirm(&self) {
        if confirmed(*self.outcome.borrow(), self.written.get()) {
            self.completion.succeed();
        }
    }

    fn write_if_ready(&self) {
        if !self.device_seen.get()
            || !self.node_seen.get()
            || self.written.get()
            || self.completion.failed()
        {
            return;
        }
        let metadata = self.metadata.borrow();
        let Some(metadata) = metadata.as_ref() else {
            return;
        };
        let wanted = match default_node(&self.name) {
            Ok(wanted) => wanted,
            Err(error) => return self.completion.fail(format!("{error:#}")),
        };
        self.written.set(true);
        metadata.set_property(
            0,
            configured_default_key(self.kind),
            Some("Spa:String:JSON"),
            Some(&wanted),
        );
        self.confirm();
    }

    fn info(&self, properties: Option<&DictRef>) {
        let Some(properties) = told(properties) else {
            return;
        };
        if !device_properties_match(&self.device.adapter, &self.device.address, properties) {
            self.completion
                .fail("PipeWire routing device changed identity");
            return;
        }
        self.device_seen.set(true);
        self.write_if_ready();
    }

    fn bind_device(
        self: &Rc<Self>,
        registry: &RegistryRc,
        global: &Global<'_>,
        objects: &mut Objects,
    ) -> Result<()> {
        let device = registry
            .bind::<Device, _>(global)
            .context("bind PipeWire routing device")?;
        let state = Rc::clone(self);
        let listener = device
            .add_listener_local()
            .info(move |info| state.info(info.props()))
            .register();
        objects.retain(global.id, device, listener);
        Ok(())
    }

    fn bind_metadata(
        self: &Rc<Self>,
        registry: &RegistryRc,
        global: &Global<'_>,
        objects: &mut Objects,
    ) -> Result<()> {
        if let Some(previous) = self.metadata_id.replace(Some(global.id)) {
            objects.remove(previous);
        }
        let metadata = Rc::new(
            registry
                .bind::<Metadata, _>(global)
                .context("bind PipeWire default metadata")?,
        );
        let state = Rc::clone(self);
        let listener = metadata
            .add_listener_local()
            .property(move |subject, key, _, value| {
                if subject == 0 {
                    observe(
                        &mut state.outcome.borrow_mut(),
                        state.kind,
                        &state.name,
                        key,
                        value,
                    );
                    state.confirm();
                }
                0
            })
            .register();
        *self.metadata.borrow_mut() = Some(Rc::clone(&metadata));
        // Listeners live outside state so their Rc callbacks cannot form a cycle.
        objects.retain(global.id, metadata, listener);
        Ok(())
    }

    fn observe(
        self: &Rc<Self>,
        registry: &RegistryRc,
        global: &Global<'_>,
        objects: &mut Objects,
    ) -> Result<()> {
        match global.type_ {
            ObjectType::Device if object_matches(global, self.device.id, self.device.serial) => {
                self.bind_device(registry, global, objects)?;
            }
            ObjectType::Node if object_matches(global, self.node_id, self.node_serial) => {
                anyhow::ensure!(
                    global.props.is_some_and(|props| {
                        props.get("device.id").and_then(|id| id.parse::<u32>().ok())
                            == Some(self.device.id)
                            && props.get("node.name") == Some(self.name.as_str())
                            && endpoint_kind(props.get("media.class")) == Some(self.kind)
                    }),
                    "PipeWire endpoint changed identity"
                );
                self.node_seen.set(true);
            }
            ObjectType::Metadata
                if global.props.and_then(|props| props.get("metadata.name")) == Some("default") =>
            {
                self.bind_metadata(registry, global, objects)?;
            }
            _ => {}
        }
        // Serial checks alone do not protect against server restarts: device
        // info must also confirm the adapter/address before any write.
        self.write_if_ready();
        Ok(())
    }
}

/// Route to a current public endpoint after validating its device and object serials.
pub fn set_default_node(
    target: &AudioDevice,
    endpoint: &AudioEndpoint,
) -> Result<DefaultRouteOutcome> {
    anyhow::ensure!(
        target.serial.is_some()
            && !target.adapter.is_empty()
            && endpoint.serial.is_some()
            && !endpoint.name.is_empty()
            && !endpoint.internal
            && target
                .endpoints
                .iter()
                .any(|node| node.pipewire_id == endpoint.pipewire_id
                    && node.serial == endpoint.serial),
        "PipeWire endpoint identity is unavailable or does not belong to this device"
    );
    let session = pipewire_session()?;
    let completion = Completion::new(&session.main_loop);
    let _core_listener = completion.watch_core(&session.core);
    let state = Rc::new(RouteChange {
        device: target.into(),
        node_id: endpoint.pipewire_id,
        node_serial: endpoint.serial,
        name: endpoint.name.clone(),
        kind: endpoint.kind,
        completion: completion.clone(),
        outcome: RefCell::default(),
        device_seen: Cell::new(false),
        node_seen: Cell::new(false),
        written: Cell::new(false),
        metadata_id: Cell::new(None),
        metadata: RefCell::default(),
    });
    let observed = Rc::clone(&state);
    let removed = Rc::clone(&state);
    let registry_weak = session.registry.downgrade();
    let objects = RefCell::new(Objects::default());
    let _registry_listener = session
        .registry
        .add_listener_local()
        .global(move |global| {
            if let Some(registry) = registry_weak.upgrade()
                && let Err(error) = observed.observe(&registry, global, &mut objects.borrow_mut())
            {
                observed.completion.fail(format!("{error:#}"));
            }
        })
        .global_remove(move |id| {
            if removed.metadata_id.get() == Some(id)
                || id == removed.device.id
                || id == removed.node_id
            {
                removed
                    .completion
                    .fail("PipeWire routing target or default metadata disappeared");
            }
        })
        .register();
    completion.wait(OPERATION_TIMEOUT)?;
    state.came_to()
}

fn configured_default_key(kind: EndpointKind) -> &'static str {
    match kind {
        EndpointKind::Sink => "default.configured.audio.sink",
        EndpointKind::Source => "default.configured.audio.source",
    }
}

fn effective_default_key(kind: EndpointKind) -> &'static str {
    match kind {
        EndpointKind::Sink => "default.audio.sink",
        EndpointKind::Source => "default.audio.source",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Cell, Completion, DefaultRouteOutcome, EndpointKind, RefCell, RouteChange,
        configured_default_key, confirmed, effective_default_key, observe,
    };

    fn change() -> anyhow::Result<RouteChange> {
        crate::audio::initialize();
        let main_loop = pipewire::main_loop::MainLoopRc::new(None)?;
        Ok(RouteChange {
            device: (&crate::audio::tests::audio_device()).into(),
            node_id: 10,
            node_serial: Some(100),
            name: "logical".into(),
            kind: EndpointKind::Sink,
            completion: Completion::new(&main_loop),
            outcome: RefCell::default(),
            device_seen: Cell::new(false),
            node_seen: Cell::new(false),
            written: Cell::new(false),
            metadata_id: Cell::new(None),
            metadata: RefCell::default(),
        })
    }

    /// The time is over, and PipeWire has stored the wish without following it.
    #[test]
    fn a_default_may_be_configured_and_have_no_effect() -> anyhow::Result<()> {
        let change = change()?;
        let (kind, wanted) = (EndpointKind::Sink, Some(r#"{"name":"logical"}"#));
        let says = |key, value| {
            let mut outcome = change.outcome.borrow_mut();
            observe(&mut outcome, kind, "logical", Some(key), value);
        };
        says(configured_default_key(kind), wanted);
        // It was so before anything was written.
        assert!(change.came_to().is_err());
        change.written.set(true);
        says(effective_default_key(kind), Some(r#"{"name":"other"}"#));
        change.confirm();
        let configured = DefaultRouteOutcome {
            configured: true,
            effective: false,
        };
        assert!(
            !change
                .completion
                .wait(std::time::Duration::from_millis(1))?
        );
        assert_eq!(change.came_to()?, configured);
        says(configured_default_key(kind), None);
        assert!(change.came_to().is_err());
        Ok(())
    }

    /// The device may change in another way while its default is set. It says so without its
    /// properties, for they are as before.
    #[test]
    fn a_device_is_another_one_only_if_it_says_so() -> anyhow::Result<()> {
        let change = change()?;
        let unchanged = pipewire::properties::PropertiesBox::new();
        let properties = |adapter: &str| {
            let path = format!("/org/bluez/{adapter}/dev_AA_BB_CC_DD_EE_FF");
            pipewire::properties::properties! {
                "api.bluez5.address" => "aa:bb:cc:dd:ee:ff",
                "api.bluez5.path" => path.as_str(),
            }
        };
        change.info(Some(unchanged.dict()));
        assert!(!change.completion.failed() && !change.device_seen.get());
        change.info(Some(properties("hci0").dict()));
        change.info(Some(unchanged.dict()));
        assert!(!change.completion.failed() && change.device_seen.get());
        change.info(Some(properties("hci1").dict()));
        assert!(change.completion.failed());
        Ok(())
    }

    #[test]
    fn route_confirmation_requires_a_write_and_matching_configured_and_effective_defaults() {
        let expected = Some(r#"{"name":"logical"}"#);
        for kind in [EndpointKind::Sink, EndpointKind::Source] {
            let mut outcome = DefaultRouteOutcome::default();
            let configured = Some(configured_default_key(kind));
            let effective = Some(effective_default_key(kind));
            observe(&mut outcome, kind, "logical", configured, expected);
            for value in [None, Some("invalid JSON"), Some(r#"{"name":"other"}"#)] {
                observe(&mut outcome, kind, "logical", effective, value);
                assert!(!confirmed(outcome, true));
            }
            observe(&mut outcome, kind, "logical", effective, expected);
            assert!(confirmed(outcome, true));
            assert!(!confirmed(outcome, false));
            observe(&mut outcome, kind, "logical", Some("unrelated"), None);
            assert!(confirmed(outcome, true));
            observe(&mut outcome, kind, "logical", None, None);
            assert!(!outcome.configured && !outcome.effective);
        }
    }
}
