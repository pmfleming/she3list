use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    rc::Rc,
};

use anyhow::{Context, Result};
use bt_api::audio::ProfileMode;
use pipewire as pw;
use pw::{device::Device, spa::utils::dict::DictRef, types::ObjectType};

use super::{
    AudioDevice, AudioProfile, Completion, DeviceIdentity, Global, OPERATION_TIMEOUT, Objects,
    RegistryRc, device_properties_match, object_matches, pipewire_session, told,
};

pub(super) fn parse_profile(pod: &pw::spa::pod::Pod) -> Option<AudioProfile> {
    use pw::spa::pod::{Value, deserialize::PodDeserializer};

    let (_, Value::Object(object)) =
        PodDeserializer::deserialize_from::<Value>(pod.as_bytes()).ok()?
    else {
        return None;
    };
    if object.type_ != pw::spa::sys::SPA_TYPE_OBJECT_ParamProfile {
        return None;
    }
    let mut values = ProfileValues::default();
    for property in object.properties {
        values.apply(property.key, property.value);
    }
    values.finish()
}

#[derive(Default)]
struct ProfileValues {
    index: Option<u32>,
    name: Option<String>,
    description: Option<String>,
    available: bool,
    priority: i32,
}

impl ProfileValues {
    fn apply(&mut self, key: u32, value: pw::spa::pod::Value) {
        use pw::spa::pod::Value;

        match (key, value) {
            (pw::spa::sys::SPA_PARAM_PROFILE_index, Value::Int(value)) => {
                self.index = u32::try_from(value).ok()
            }
            (pw::spa::sys::SPA_PARAM_PROFILE_name, Value::String(value)) => self.name = Some(value),
            (pw::spa::sys::SPA_PARAM_PROFILE_description, Value::String(value)) => {
                self.description = Some(value)
            }
            (pw::spa::sys::SPA_PARAM_PROFILE_available, Value::Id(value)) => {
                self.available = value.0 != pw::spa::sys::SPA_PARAM_AVAILABILITY_no
            }
            (pw::spa::sys::SPA_PARAM_PROFILE_priority, Value::Int(value)) => self.priority = value,
            _ => {}
        }
    }

    fn finish(self) -> Option<AudioProfile> {
        let name = self.name.unwrap_or_default();
        let description = self.description.unwrap_or_default();
        Some(AudioProfile {
            index: self.index?,
            mode: profile_mode(&name),
            codec: profile_codec(&name),
            name,
            description,
            available: self.available,
            priority: self.priority,
        })
    }
}

pub(super) fn profile_mode(name: &str) -> ProfileMode {
    if name == "off" {
        return ProfileMode::Off;
    }
    [
        ("a2dp-", ProfileMode::HighFidelity),
        ("headset-", ProfileMode::Headset),
        ("handsfree-", ProfileMode::Headset),
        ("bap-", ProfileMode::LeAudio),
        ("asha-", ProfileMode::HearingAid),
    ]
    .into_iter()
    .find_map(|(prefix, mode)| name.starts_with(prefix).then_some(mode))
    .unwrap_or(ProfileMode::Other)
}

/// Profile names are machine identifiers; translated descriptions are not data.
/// The highest-priority codec has an unsuffixed name, so its codec remains unknown
/// until an active endpoint reports api.bluez5.codec.
pub(super) fn profile_codec(name: &str) -> Option<String> {
    [
        "a2dp-sink",
        "a2dp-source",
        "a2dp-duplex",
        "headset-head-unit",
        "handsfree-head-unit",
        "bap-broadcast-sink",
        "bap-broadcast-source",
        "bap-sink",
        "bap-source",
        "bap-duplex",
        "asha-sink",
    ]
    .into_iter()
    .find_map(|base| {
        name.strip_prefix(base)?
            .strip_prefix('-')
            .and_then(codec_name)
    })
}

pub(super) fn codec_name(value: &str) -> Option<String> {
    (!value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
    .then(|| value.to_owned())
}

/// Activate a profile on the adapter-scoped, serial-validated device and confirm it.
/// Returns an error if the device/profile disappears or activation is not observed.
pub fn set_profile(target: &AudioDevice, index: u32) -> Result<()> {
    anyhow::ensure!(
        target.serial.is_some() && !target.adapter.is_empty(),
        "PipeWire device identity is unavailable"
    );
    let bytes = profile_parameter(index)?;
    let session = pipewire_session()?;
    let registry = &session.registry;
    let registry_weak = registry.downgrade();
    let completion = Completion::new(&session.main_loop);
    let _core_listener = completion.watch_core(&session.core);
    let change = Rc::new(ProfileChange {
        target: DeviceIdentity::from(target),
        index,
        bytes,
        completion: completion.clone(),
        written: Cell::new(false),
    });
    let target_id = Rc::new(Cell::new(None));
    let removed_id = target_id.clone();
    let removed = completion.clone();
    let objects = RefCell::new(Objects::default());
    let _registry_listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_ != ObjectType::Device
                || !object_matches(global, change.target.id, change.target.serial)
            {
                return;
            }
            let Some(registry) = registry_weak.upgrade() else {
                return;
            };
            target_id.set(Some(global.id));
            if let Err(error) = apply_profile(&registry, global, &change, &objects) {
                change
                    .completion
                    .fail(format!("apply PipeWire Bluetooth profile: {error:#}"));
            }
        })
        .global_remove(move |id| {
            if removed_id.get() == Some(id) {
                removed.fail("PipeWire Bluetooth device disappeared during profile change");
            }
        })
        .register();
    if !completion.wait(OPERATION_TIMEOUT)? {
        anyhow::bail!(
            "PipeWire profile activation was not observed before the deadline; the write may still complete"
        );
    }
    Ok(())
}

fn profile_parameter(index: u32) -> Result<Vec<u8>> {
    use pw::spa::pod::{Object, Property, Value, serialize::PodSerializer};

    let index = i32::try_from(index).context("PipeWire profile index exceeds i32")?;
    let value = Value::Object(Object {
        type_: pw::spa::sys::SPA_TYPE_OBJECT_ParamProfile,
        id: pw::spa::sys::SPA_PARAM_Profile,
        properties: vec![
            Property::new(pw::spa::sys::SPA_PARAM_PROFILE_index, Value::Int(index)),
            Property::new(pw::spa::sys::SPA_PARAM_PROFILE_save, Value::Bool(true)),
        ],
    });
    Ok(PodSerializer::serialize(Cursor::new(Vec::new()), &value)
        .context("serialize PipeWire profile parameter")?
        .0
        .into_inner())
}

// One operation state is shared by all bindings/callbacks. A write is recorded
// only after the writer runs successfully; any terminal failure prevents replay.
struct ProfileChange {
    target: DeviceIdentity,
    index: u32,
    bytes: Vec<u8>,
    completion: Completion,
    written: Cell<bool>,
}

/// What a change does with the device.
trait ProfileDevice {
    fn write(&self, profile: &[u8]) -> Result<()>;
    /// It says its profile then, and not before.
    fn ask(&self);
}

impl ProfileDevice for Device {
    fn write(&self, profile: &[u8]) -> Result<()> {
        let pod = pw::spa::pod::Pod::from_bytes(profile)
            .context("decode serialized PipeWire profile parameter")?;
        self.set_param(pw::spa::param::ParamType::Profile, 0, pod);
        Ok(())
    }

    fn ask(&self) {
        self.enum_params(0, Some(pw::spa::param::ParamType::Profile), 0, 1);
    }
}

impl ProfileChange {
    /// The session manager has the profile in a process of its own, and then PipeWire says
    /// only that something changed. The new value never reaches those who subscribed to it,
    /// so this asks.
    fn info(&self, properties: Option<&DictRef>, device: &impl ProfileDevice) {
        if self.completion.failed() {
            return;
        }
        if let Some(properties) = told(properties) {
            self.identified(properties, device);
        }
        if self.written.get() && !self.completion.failed() {
            device.ask();
        }
    }

    fn identified(&self, properties: &DictRef, device: &impl ProfileDevice) {
        if !device_properties_match(&self.target.adapter, &self.target.address, properties) {
            self.completion
                .fail("PipeWire Bluetooth device changed identity");
            return;
        }
        if self.written.get() {
            return;
        }
        match device.write(&self.bytes) {
            Ok(()) => self.written.set(true),
            Err(error) => self
                .completion
                .fail(format!("write PipeWire profile: {error:#}")),
        }
    }

    fn observe(&self, parameter: pw::spa::param::ParamType, pod: Option<&pw::spa::pod::Pod>) {
        if self.written.get()
            && parameter == pw::spa::param::ParamType::Profile
            && pod
                .and_then(parse_profile)
                .is_some_and(|profile| profile.index == self.index)
        {
            self.completion.succeed();
        }
    }
}

fn apply_profile(
    registry: &RegistryRc,
    global: &Global<'_>,
    change: &Rc<ProfileChange>,
    objects: &RefCell<Objects>,
) -> Result<()> {
    let device = Rc::new(
        registry
            .bind::<Device, _>(global)
            .context("bind PipeWire device for profile change")?,
    );
    let weak = Rc::downgrade(&device);
    let checked = Rc::clone(change);
    let applied = Rc::clone(change);
    let listener = device
        .add_listener_local()
        .info(move |info| {
            if let Some(device) = weak.upgrade() {
                checked.info(info.props(), &*device);
            }
        })
        .param(move |_, parameter, _, _, pod| applied.observe(parameter, pod))
        .register();
    // Rebinding must retain observations even after this operation has written.
    device.subscribe_params(&[pw::spa::param::ParamType::Profile]);
    objects.borrow_mut().retain(global.id, device, listener);
    Ok(())
}

#[cfg(test)]
mod tests;
