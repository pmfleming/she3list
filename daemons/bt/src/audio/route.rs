//! Default-route writes confirmed through PipeWire's configured and effective defaults.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anyhow::{Context, Result};
use pw::{device::Device, metadata::Metadata, types::ObjectType};
use serde::Serialize;

use super::{
    AudioDevice, AudioEndpoint, Completion, DeviceIdentity, EndpointKind, Global,
    OPERATION_TIMEOUT, Objects, RegistryRc, default_node_name, device_properties_match,
    endpoint_kind, object_matches, pipewire_session, probe, pw,
};

/// Make this Bluetooth device's sink the PipeWire default; performs blocking I/O.
pub(super) fn set_default_sink(adapter: &str, address: &str) -> Result<DefaultRouteOutcome> {
    let devices = probe()?;
    let device = devices
        .iter()
        .find(|device| device.adapter == adapter && device.address.eq_ignore_ascii_case(address))
        .context("Bluetooth audio device is unavailable")?;
    let endpoint = device
        .sink
        .as_ref()
        .context("requested Bluetooth audio endpoint is unavailable")?;
    if endpoint.name.is_empty() {
        anyhow::bail!("requested Bluetooth audio endpoint has no PipeWire node name");
    }
    set_default_node(device, endpoint)
}

/// Separately observed configured preference and effective policy-selected route.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct DefaultRouteOutcome {
    /// PipeWire stored the requested node as the configured default.
    pub configured: bool,
    /// The session policy actually selected the requested node.
    pub effective: bool,
}

impl DefaultRouteOutcome {
    fn confirmed(&self, written: bool) -> bool {
        written && self.configured && self.effective
    }

    fn observe(
        &mut self,
        kind: EndpointKind,
        expected: &str,
        key: Option<&str>,
        value: Option<&str>,
    ) {
        let matches = value.and_then(default_node_name).as_deref() == Some(expected);
        match key {
            Some(key) if key == configured_default_key(kind) => self.configured = matches,
            Some(key) if key == effective_default_key(kind) => self.effective = matches,
            None => *self = Self::default(),
            _ => {}
        }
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
    fn confirm(&self) {
        if self.outcome.borrow().confirmed(self.written.get()) {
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
        self.written.set(true);
        metadata.set_property(
            0,
            configured_default_key(self.kind),
            Some("Spa:String:JSON"),
            Some(&serde_json::json!({ "name": self.name }).to_string()),
        );
        self.confirm();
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
            .info(move |info| {
                let Some(properties) = info.props() else {
                    return;
                };
                if !device_properties_match(
                    &state.device.adapter,
                    &state.device.address,
                    properties,
                ) {
                    state
                        .completion
                        .fail("PipeWire routing device changed identity");
                    return;
                }
                state.device_seen.set(true);
                state.write_if_ready();
            })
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
                    state
                        .outcome
                        .borrow_mut()
                        .observe(state.kind, &state.name, key, value);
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
    let outcome = *state.outcome.borrow();
    anyhow::ensure!(
        state.written.get() && outcome.configured,
        "PipeWire did not confirm the requested default before the deadline (target may have disappeared)"
    );
    Ok(outcome)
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
    use super::{DefaultRouteOutcome, EndpointKind, configured_default_key, effective_default_key};

    #[test]
    fn route_confirmation_requires_a_write_and_matching_configured_and_effective_defaults() {
        let expected = Some(r#"{"name":"logical"}"#);
        for kind in [EndpointKind::Sink, EndpointKind::Source] {
            let mut outcome = DefaultRouteOutcome::default();
            let configured = Some(configured_default_key(kind));
            let effective = Some(effective_default_key(kind));
            outcome.observe(kind, "logical", configured, expected);
            for value in [None, Some("invalid JSON"), Some(r#"{"name":"other"}"#)] {
                outcome.observe(kind, "logical", effective, value);
                assert!(!outcome.confirmed(true));
            }
            outcome.observe(kind, "logical", effective, expected);
            assert!(outcome.confirmed(true));
            assert!(!outcome.confirmed(false));
            outcome.observe(kind, "logical", Some("unrelated"), None);
            assert!(outcome.confirmed(true));
            outcome.observe(kind, "logical", None, None);
            assert!(!outcome.configured && !outcome.effective);
        }
    }
}
