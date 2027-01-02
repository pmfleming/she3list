use std::collections::{HashMap, HashSet};

use anyhow::Result;

use bt_api::model::{
    Adapter, Battery, Device, DeviceCapabilities, NoiseControl, Provisioning, RssiKind, Snapshot,
    Unsupported,
};

use crate::{
    fast_pair::{FAST_PAIR_SERVICE_UUID, MESSAGE_STREAM_UUID},
    identity::{DeviceIdentityRegistry, RememberedPresentationValues},
    presentation::{presentation_components, presentation_type},
};

use crate::time::unix_time_ms;

use super::{BluezBackend, CACHE_TTL, opaque_key};

mod assembly;
pub(super) mod objects;

pub(super) struct CachedDevice {
    device: Device,
    observed_at_ms: u64,
}

pub(super) async fn build(backend: &BluezBackend) -> Result<Snapshot> {
    let now_ms = unix_time_ms();
    backend
        .device_cache
        .lock()
        .await
        .retain(|_, cached| cache_entry_is_fresh(cached.observed_at_ms, now_ms));
    // One GetManagedObjects reply replaces per-adapter and per-device property reads.
    let objects = objects::fetch(&backend.system_bus).await?;
    let there = objects::all_devices(&objects)?;
    let objects = objects::decode(&objects)?;
    let mut snapshot = Snapshot::default();
    for objects::AdapterObjects { adapter, devices } in objects {
        backend
            .identities
            .register_adapter(&adapter.name, &adapter.address);
        let adapter_key = opaque_key("adapter", &adapter.address);
        let mut live = Vec::with_capacity(devices.len());
        for device in devices {
            live.extend(device_snapshot(backend, &adapter, device, &adapter_key).await);
        }
        extend_cached_devices(
            &mut live,
            backend.device_cache.lock().await.values(),
            &adapter_key,
            unix_time_ms(),
        );
        snapshot
            .adapters
            .push(adapter_snapshot(adapter, adapter_key));
        snapshot.devices.extend(live);
    }
    snapshot
        .adapters
        .sort_by(|left, right| left.key.cmp(&right.key));
    snapshot.devices.sort_by_key(|device| {
        (
            !device.state.connected,
            !device.state.paired,
            device.identity.name.to_lowercase(),
        )
    });
    // Not one of which the daemon is still finding out what has become of it.
    snapshot.left_over = backend.identities.left_over(&there);
    (snapshot.left_over).retain(|it| !backend.goings.is_uncertain(&it.key));
    let left_over = |key: &str| snapshot.left_over.iter().any(|it| it.key == key);
    // It was there a moment ago, and is told once.
    (snapshot.devices).retain(|it| !left_over(&it.key));
    let powered = snapshot.adapters.iter().any(|adapter| adapter.powered);
    let switch = backend.radio_switch.as_ref();
    snapshot.radio = crate::rfkill::radio_state(switch, snapshot.adapters.len(), powered);
    snapshot.keyring = backend.keyring.seen();
    snapshot.keys_waiting = backend.keyring.waiting();
    snapshot.management = backend.management.policy();
    tracing::debug!(
        adapters = snapshot.adapters.len(),
        devices = snapshot.devices.len(),
        "BlueZ snapshot completed"
    );
    Ok(snapshot)
}

fn extend_cached_devices<'a>(
    devices: &mut Vec<Device>,
    cached: impl Iterator<Item = &'a CachedDevice>,
    adapter_key: &str,
    now_ms: u64,
) {
    let included = devices
        .iter()
        .map(|device| device.key.as_str())
        .collect::<HashSet<_>>();
    // Stage references, not cloned device keys or full snapshots, before extending the live list.
    let missing = cached
        .filter(|cached| {
            cached.device.adapter_key == adapter_key
                && !included.contains(cached.device.key.as_str())
                && cache_entry_is_fresh(cached.observed_at_ms, now_ms)
        })
        .collect::<Vec<_>>();
    devices.extend(missing.into_iter().map(cached_device_view));
}

fn adapter_snapshot(adapter: objects::AdapterObject, key: String) -> Adapter {
    Adapter {
        key,
        name: adapter.name,
        alias: adapter.alias,
        address: adapter.address,
        address_type: adapter.address_type,
        powered: adapter.powered,
        discovering: adapter.discovering,
        discoverable: adapter.discoverable,
        pairable: adapter.pairable,
        discoverable_timeout: adapter.discoverable_timeout,
        pairable_timeout: adapter.pairable_timeout,
        modalias: adapter.modalias,
    }
}

struct DeviceMetadata {
    alias: String,
    remote_name: Option<String>,
    address_type: String,
    icon: Option<String>,
    services_resolved: bool,
    legacy_pairing: bool,
    modalias: Option<String>,
    uuids: Vec<String>,
}

struct BluezDeviceState {
    paired: bool,
    connected: bool,
    trusted: bool,
    blocked: bool,
    wake_allowed: Option<bool>,
}

async fn device_snapshot(
    backend: &BluezBackend,
    adapter: &objects::AdapterObject,
    device: objects::DeviceObject,
    adapter_key: &str,
) -> Option<Device> {
    let objects::DeviceObject {
        address: identity,
        state,
        metadata,
        bonded,
        battery_percentage,
        service_data,
    } = device;
    let adapter_name = adapter.name.as_str();
    let observation = backend
        .observations
        .lock()
        .await
        .get(adapter_name, identity);
    let signal_live = observation
        .as_ref()
        .is_some_and(|seen| seen.live(adapter.discovering));
    let present = state.connected || signal_live;
    let key = if state.paired {
        let key = backend.identities.promote_device(adapter_name, identity);
        backend.goings.saw_paired(&key);
        key
    } else {
        backend.identities.device_key(adapter_name, identity)
    };
    let now_ms = unix_time_ms();
    let (cached, signal) = {
        let cache = backend.device_cache.lock().await;
        let cached = cache
            .get(&key)
            .filter(|cached| cache_entry_is_fresh(cached.observed_at_ms, now_ms));
        (
            cached.is_some(),
            assembly::Signal::resolve(observation.as_ref(), cached, signal_live),
        )
    };
    let signal = signal.with_link(backend.link_signals.lock().await.get(
        adapter_name,
        identity,
        state.connected,
    ));
    if !should_include_device(state.paired, present, cached) {
        tracing::trace!(device_key = %key, paired = state.paired, present, "device omitted from snapshot");
        return None;
    }
    let observed_battery =
        device_batteries(identity, state.connected, battery_percentage, backend).await;
    let (fast_pair_features, vendor_noise_control) = vendor_readings(
        backend,
        adapter_name,
        identity,
        service_data,
        state.connected,
    )
    .await;
    let presentation = presentation(
        &backend.identities,
        &key,
        state.paired,
        state.connected,
        metadata.icon.as_deref(),
        fast_pair_features
            .as_ref()
            .and_then(|features| features.model_id.as_deref()),
        observed_battery,
    );
    let snapshot = assembly::build(
        assembly::Context {
            key: key.clone(),
            adapter_key: adapter_key.to_string(),
            address: identity.to_string(),
            policy: backend.management.device_policy(&key),
        },
        assembly::Reading {
            state,
            metadata,
            bonded,
            features: fast_pair_features,
            vendor_noise_control,
            last_disconnect: backend.disconnects.lock().await.get(adapter_name, identity),
        },
        presentation,
        signal,
    );
    if let Some(entry) = assembly::cache_entry(&snapshot, now_ms) {
        backend.device_cache.lock().await.insert(key, entry);
    }
    Some(snapshot)
}

/// Fast Pair features and vendor-channel noise control, when providers run.
async fn vendor_readings(
    backend: &BluezBackend,
    adapter: &str,
    address: bluer::Address,
    service_data: Option<HashMap<bluer::Uuid, Vec<u8>>>,
    connected: bool,
) -> (
    Option<bt_api::model::FastPairFeatures>,
    Option<NoiseControl>,
) {
    let features = match backend.providers.fast_pair.as_deref() {
        Some(provider) => {
            let service_data = service_data.as_ref();
            provider
                .features(adapter, address, service_data, connected)
                .await
        }
        None => None,
    };
    let noise_control = match backend.providers.sony.as_deref() {
        Some(provider) if connected => provider.noise_control(address).await,
        _ => None,
    };
    (features, noise_control)
}

struct ResolvedPresentation {
    icon: Option<String>,
    device_type: String,
    model_id: Option<String>,
    components: Vec<String>,
    battery: Vec<Battery>,
    battery_live: bool,
    battery_last_known: bool,
}

fn presentation(
    identities: &DeviceIdentityRegistry,
    key: &str,
    paired: bool,
    connected: bool,
    icon: Option<&str>,
    model_id: Option<&str>,
    battery: Vec<Battery>,
) -> ResolvedPresentation {
    let remembered = if paired {
        identities.remember_presentation(key, icon, model_id, &battery)
    } else {
        identities.forget_presentation(key);
        RememberedPresentationValues {
            device_type: presentation_type(icon, &battery).into(),
            components: presentation_components(&battery),
            model_id: model_id.map(Into::into),
            icon: icon.map(Into::into),
            battery: Default::default(),
        }
    };
    let restored_icon = icon.is_none_or(|icon| icon.trim().is_empty()) && remembered.icon.is_some();
    let restored_battery = !connected && battery.is_empty() && !remembered.battery.is_empty();
    tracing::trace!(
        device_key = key,
        restored_icon,
        restored_battery,
        restored_model = model_id.is_none() && remembered.model_id.is_some(),
        restored_components = battery.is_empty() && !remembered.components.is_empty(),
        "resolved snapshot presentation"
    );
    let battery = if restored_battery {
        // Only disconnected fallback needs owned copies of remembered readings.
        remembered.battery.to_vec()
    } else {
        battery
    };
    ResolvedPresentation {
        icon: remembered.icon,
        device_type: remembered.device_type,
        model_id: remembered.model_id,
        components: remembered.components,
        battery_live: connected && !battery.is_empty(),
        battery_last_known: !connected && !battery.is_empty(),
        battery,
    }
}

fn cached_device_view(cached: &CachedDevice) -> Device {
    let mut device = cached.device.clone();
    device.state.connected = false;
    device.state.last_disconnect = None;
    device.presentation.present = false;
    device.presentation.signal_live = false;
    if !device.presentation.battery.is_empty() {
        device.presentation.battery_live = false;
        device.presentation.battery_last_known = true;
    }
    device.presentation.noise_control = None;
    let has_fast_pair = has_fast_pair_service(&device.services.uuids);
    device.capabilities = device_capabilities(
        device.state.paired,
        false,
        device.state.blocked,
        device.state.wake_allowed,
        has_fast_pair,
        device.presentation.fast_pair.as_ref(),
        None,
    );
    device
}

fn cache_entry_is_fresh(observed_at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(observed_at_ms) <= CACHE_TTL.as_millis() as u64
}

const fn should_include_device(paired: bool, present: bool, cached: bool) -> bool {
    paired || present || cached
}

async fn device_batteries(
    identity: bluer::Address,
    connected: bool,
    bluez_percentage: Option<u8>,
    backend: &BluezBackend,
) -> Vec<Battery> {
    let mut component_battery = match (connected, backend.providers.fast_pair.as_deref()) {
        (true, Some(provider)) => provider.batteries(identity).await,
        _ => Vec::new(),
    };
    if let (true, Some(provider)) = (connected, backend.providers.maestro.as_deref()) {
        supplement_components(&mut component_battery, provider.batteries(identity).await);
    }
    if !component_battery.is_empty() {
        return component_battery;
    }
    bluez_percentage
        .map(crate::presentation::bluez_battery)
        .into_iter()
        .collect()
}

/// Vendor channels only fill components Fast Pair left unknown, such as the
/// Pixel Buds case.
fn supplement_components(readings: &mut Vec<Battery>, vendor: Vec<Battery>) {
    for battery in vendor {
        if !readings
            .iter()
            .any(|reading| reading.component == battery.component)
        {
            readings.push(battery);
        }
    }
}

fn device_capabilities(
    paired: bool,
    connected: bool,
    blocked: bool,
    wake_allowed: Option<bool>,
    has_fast_pair: bool,
    fast_pair: Option<&bt_api::model::FastPairFeatures>,
    vendor_noise_control: Option<&NoiseControl>,
) -> DeviceCapabilities {
    let (can_provision_fast_pair, can_set_multipoint, fast_pair_noise_control) =
        fast_pair_capabilities(paired, connected, has_fast_pair, fast_pair);
    let can_set_noise_control = fast_pair_noise_control
        || (paired
            && connected
            && vendor_noise_control.is_some_and(|noise| !noise.settable_modes.is_empty()));
    DeviceCapabilities {
        can_pair: !paired && !blocked,
        can_connect: !connected && !blocked,
        can_disconnect: connected,
        can_remove: paired,
        can_trust: paired,
        can_block: true,
        can_wake: wake_allowed.is_some(),
        can_rename: true,
        can_send_file: paired && !blocked,
        can_provision_fast_pair: can_provision_fast_pair && !blocked,
        can_set_multipoint: can_set_multipoint && !blocked,
        can_set_noise_control: can_set_noise_control && !blocked,
        unsupported: unsupported(
            paired,
            connected,
            wake_allowed,
            can_provision_fast_pair,
            can_set_multipoint,
            can_set_noise_control,
        ),
    }
}

fn has_fast_pair_service(uuids: &[String]) -> bool {
    uuids.iter().any(|uuid| {
        uuid.eq_ignore_ascii_case(FAST_PAIR_SERVICE_UUID)
            || uuid.eq_ignore_ascii_case(MESSAGE_STREAM_UUID)
    })
}

fn fast_pair_capabilities(
    paired: bool,
    connected: bool,
    has_fast_pair: bool,
    features: Option<&bt_api::model::FastPairFeatures>,
) -> (bool, bool, bool) {
    let Some(features) = features.filter(|_| paired && connected && has_fast_pair) else {
        return (false, false, false);
    };
    let multipoint = features.authenticated_controls
        && features
            .multipoint
            .is_some_and(|multipoint| multipoint.supported && multipoint.configurable);
    let noise_control = features.controls_available
        && features.noise_control.as_ref().is_some_and(|noise| {
            matches!(noise.version, 1 | 2) && !noise.settable_modes.is_empty()
        });
    let provisioning = features.provisioning == Provisioning::Possible;
    (provisioning, multipoint, noise_control)
}

fn unsupported(
    paired: bool,
    connected: bool,
    wake_allowed: Option<bool>,
    can_provision_fast_pair: bool,
    can_set_multipoint: bool,
    can_set_noise_control: bool,
) -> Vec<Unsupported> {
    [
        (paired, Unsupported::Pair),
        (connected, Unsupported::Connect),
        (!connected, Unsupported::Disconnect),
        (wake_allowed.is_none(), Unsupported::Wake),
        (!paired, Unsupported::SendFile),
        (!can_provision_fast_pair, Unsupported::ProvisionFastPair),
        (!can_set_multipoint, Unsupported::SetMultipoint),
        (!can_set_noise_control, Unsupported::SetNoiseControl),
    ]
    .into_iter()
    .filter_map(|(cannot, what)| cannot.then_some(what))
    .collect()
}

fn service_label(uuid: &str) -> &'static str {
    if uuid.eq_ignore_ascii_case(MESSAGE_STREAM_UUID) {
        return "Fast Pair Message Stream";
    }
    if uuid.eq_ignore_ascii_case(FAST_PAIR_SERVICE_UUID) {
        return "Fast Pair Service";
    }
    // Only Bluetooth-base UUIDs carry assigned 16-bit service identifiers.
    // A vendor UUID with the same four characters must not be mislabeled.
    let normalized = uuid.to_ascii_lowercase();
    let assigned = normalized
        .strip_prefix("0000")
        .and_then(|uuid| uuid.strip_suffix("-0000-1000-8000-00805f9b34fb"));
    SERVICE_LABELS
        .iter()
        .find(|(id, _)| Some(*id) == assigned)
        .map_or("Bluetooth service", |(_, label)| *label)
}

const SERVICE_LABELS: &[(&str, &str)] = &[
    ("1105", "Object Push"),
    ("1108", "Headset"),
    ("110a", "Audio Source"),
    ("110b", "Audio Sink"),
    ("110c", "A/V Remote Control Target"),
    ("110d", "Advanced Audio Distribution"),
    ("110e", "A/V Remote Control"),
    ("1115", "Personal Area Network"),
    ("1116", "Network Access Point"),
    ("1117", "Group Network"),
    ("111e", "Handsfree"),
    ("1124", "Human Interface Device"),
    ("1200", "Device Information"),
    ("180f", "Battery Service"),
    ("1844", "Volume Control"),
    ("1846", "Coordinated Set Identification"),
    ("184e", "Audio Stream Control"),
    ("184f", "Broadcast Audio Scan"),
    ("1850", "Published Audio Capabilities"),
    ("1853", "Common Audio"),
    ("fdf0", "Audio Streaming for Hearing Aids"),
];

#[cfg(test)]
mod tests;

fn modalias_string(value: bluer::Modalias) -> String {
    format!(
        "{}:v{:04X}p{:04X}d{:04X}",
        value.source, value.vendor, value.product, value.device
    )
}

fn signal_strength(rssi: i16) -> u8 {
    (((i32::from(rssi) + 100) * 100) / 60).clamp(0, 100) as u8
}

/// Bars for both units. Classic relative RSSI is zero inside the golden receive
/// range (positive above it), so it maps to quality and never to a percentage.
fn signal_level(rssi: i16, kind: Option<RssiKind>) -> u8 {
    match (kind, rssi) {
        (Some(RssiKind::BrEdrRelative), 0..) => 3,
        (Some(RssiKind::BrEdrRelative), -10..) => 2,
        (Some(RssiKind::BrEdrRelative), _) => 1,
        _ => match signal_strength(rssi) {
            67.. => 3,
            34.. => 2,
            _ => 1,
        },
    }
}
