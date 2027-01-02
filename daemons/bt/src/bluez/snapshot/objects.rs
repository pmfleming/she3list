//! One `GetManagedObjects` reply decoded into the BlueZ facts a snapshot reads.
//!
//! The reply is a single consistent view, so a device that disappears while a
//! snapshot is assembled can no longer fail the whole snapshot. Values keep the
//! normalization the former per-property `bluer` getters applied.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, anyhow};
use bluer::{Address, AddressType, Modalias, Uuid};
use bt_api::refusals::Trouble;
use shelllist_daemon_tokio::frames::say;
use zbus::{DBusError, OwnedVariant, fdo::ManagedObjects, wire::Variant};

use super::{BluezDeviceState, DeviceMetadata, modalias_string};
use crate::{bluez::of_the_bus, log::peer};

const SERVICE: &str = "org.bluez";
const PATH_PREFIX: &str = "/org/bluez/";
pub(in crate::bluez) const ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
pub(in crate::bluez) const DEVICE_INTERFACE: &str = "org.bluez.Device1";
pub(in crate::bluez) const BATTERY_INTERFACE: &str = "org.bluez.Battery1";

/// Reads every BlueZ object, interface and property in one round trip.
pub(in crate::bluez) async fn fetch(connection: &zbus::Connection) -> Result<ManagedObjects> {
    let answer = ask(connection).await;
    let answer = answer.inspect_err(|error| tracing::warn!(%error, "BlueZ object listing failed"));
    Ok(answer?.1)
}

/// The same with the name on the bus of the one who answered. Whoever asks says it in the log if
/// it fails.
pub(in crate::bluez) async fn ask(
    connection: &zbus::Connection,
) -> Result<(String, ManagedObjects)> {
    let reply = connection
        .call_method(
            Some(SERVICE),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .and_then(|reply| {
            let objects = reply.body().deserialize::<ManagedObjects>()?;
            let sender = reply.header().sender().map(ToString::to_string);
            Ok((sender.unwrap_or_default(), objects))
        });
    reply.map_err(|error| {
        let why = match &error {
            zbus::Error::MethodError(name, ..) => of_the_bus(name),
            zbus::Error::FDO(error) => of_the_bus(&error.name()),
            // It came from no service.
            _ => Some(Trouble::BluezAway),
        };
        let sentence = format!("list BlueZ objects: {error}");
        match why {
            Some(why) => say(why, sentence),
            None => anyhow!(sentence),
        }
    })
}

pub(super) struct AdapterObject {
    pub name: String,
    pub address: String,
    pub alias: String,
    pub address_type: String,
    pub powered: bool,
    pub discovering: bool,
    pub discoverable: bool,
    pub pairable: bool,
    pub discoverable_timeout: u32,
    pub pairable_timeout: u32,
    pub modalias: Option<String>,
}

pub(super) struct DeviceObject {
    pub address: Address,
    pub state: BluezDeviceState,
    pub metadata: DeviceMetadata,
    /// Newer BlueZ only; absent or malformed values stay unknown.
    pub bonded: Option<bool>,
    pub battery_percentage: Option<u8>,
    pub service_data: Option<HashMap<Uuid, Vec<u8>>>,
}

pub(super) struct AdapterObjects {
    pub adapter: AdapterObject,
    pub devices: Vec<DeviceObject>,
}

/// Adapters and their devices in object-path order. A malformed adapter fails
/// the view; a malformed device is skipped so its peers stay visible.
pub(super) fn decode(objects: &ManagedObjects) -> Result<Vec<AdapterObjects>> {
    let ordered = objects
        .iter()
        .map(|(path, interfaces)| (path.as_str(), interfaces))
        .collect::<BTreeMap<_, _>>();
    let mut adapters = BTreeMap::new();
    for (path, interfaces) in &ordered {
        if let (Some(name), Some(properties)) =
            (adapter_name(path), interfaces.get(ADAPTER_INTERFACE))
        {
            let adapter = decode_adapter(name, properties)
                .with_context(|| format!("decode BlueZ adapter {name}"))?;
            adapters.insert(
                name,
                AdapterObjects {
                    adapter,
                    devices: Vec::new(),
                },
            );
        }
    }
    for (path, interfaces) in ordered {
        let Some((adapter, address)) = device_path(path) else {
            continue;
        };
        let (Some(entry), Some(properties)) =
            (adapters.get_mut(adapter), interfaces.get(DEVICE_INTERFACE))
        else {
            continue;
        };
        match decode_device(address, properties, interfaces.get(BATTERY_INTERFACE)) {
            Ok(device) => entry.devices.push(device),
            Err(error) => {
                tracing::debug!(%adapter, peer = %peer(address), error = %format!("{error:#}"), "skipping malformed BlueZ device");
            }
        }
    }
    Ok(adapters.into_values().collect())
}

pub(in crate::bluez) fn path_of_device(adapter: &str, address: Address) -> String {
    let address = address.to_string().replace(':', "_");
    format!("{PATH_PREFIX}{adapter}/dev_{address}")
}

/// `Some(connected)` while BlueZ still exports the device, `None` once it is gone.
pub(in crate::bluez) fn device_connection(
    objects: &ManagedObjects,
    adapter: &str,
    address: Address,
) -> Option<bool> {
    let path = path_of_device(adapter, address);
    let properties = objects
        .iter()
        .find(|(candidate, _)| candidate.as_str() == path)?
        .1
        .get(DEVICE_INTERFACE)?;
    let connected = Properties(properties).optional::<bool>("Connected");
    Some(connected.ok().flatten().unwrap_or(false))
}

/// The devices that are paired, each with the name of its adapter.
pub(in crate::bluez) fn paired(objects: &ManagedObjects) -> impl Iterator<Item = (&str, Address)> {
    let devices = objects.iter().filter(|(_, interfaces)| {
        let device = interfaces.get(DEVICE_INTERFACE);
        let paired = device.map(|it| Properties(it).optional::<bool>("Paired"));
        matches!(paired, Some(Ok(Some(true))))
    });
    devices.filter_map(|(path, _)| device_path(path))
}

/// For the address of each adapter, the devices that BlueZ has there.
pub(in crate::bluez) fn all_devices(
    objects: &ManagedObjects,
) -> Result<HashMap<String, HashSet<Address>>> {
    let (mut names, mut all) = (HashMap::new(), HashMap::new());
    for (path, interfaces) in objects {
        if let (Some(name), Some(values)) = (adapter_name(path), interfaces.get(ADAPTER_INTERFACE))
        {
            let address: String = Properties(values).required("Address")?;
            // As the daemon writes it down.
            let address = address.parse::<Address>().context("parse Address")?;
            let address = address.to_string();
            names.insert(name, address.clone());
            all.insert(address, HashSet::new());
        }
    }
    for (path, interfaces) in objects {
        if let Some((name, device)) = device_path(path)
            && interfaces.contains_key(DEVICE_INTERFACE)
            && let Some(devices) = names.get(name).and_then(|it| all.get_mut(it))
        {
            devices.insert(device);
        }
    }
    Ok(all)
}

pub(in crate::bluez) fn adapter_name(path: &str) -> Option<&str> {
    path.strip_prefix(PATH_PREFIX)
        .filter(|name| !name.is_empty() && !name.contains('/'))
}

pub(in crate::bluez) fn device_path(path: &str) -> Option<(&str, Address)> {
    let (adapter, device) = path.strip_prefix(PATH_PREFIX)?.split_once('/')?;
    let address = device.strip_prefix("dev_")?;
    if adapter.is_empty() || address.contains('/') {
        return None;
    }
    Some((adapter, address.replace('_', ":").parse().ok()?))
}

fn decode_adapter(name: &str, values: &HashMap<String, OwnedVariant>) -> Result<AdapterObject> {
    let properties = Properties(values);
    Ok(AdapterObject {
        name: name.to_string(),
        address: properties
            .required::<String>("Address")?
            .parse::<Address>()
            .context("parse Address")?
            .to_string(),
        alias: properties.required("Alias")?,
        address_type: properties.address_type()?,
        powered: properties.required("Powered")?,
        discovering: properties.required("Discovering")?,
        discoverable: properties.required("Discoverable")?,
        pairable: properties.required("Pairable")?,
        discoverable_timeout: properties.required("DiscoverableTimeout")?,
        pairable_timeout: properties.required("PairableTimeout")?,
        modalias: properties.modalias()?,
    })
}

fn decode_device(
    address: Address,
    values: &HashMap<String, OwnedVariant>,
    battery: Option<&HashMap<String, OwnedVariant>>,
) -> Result<DeviceObject> {
    let properties = Properties(values);
    Ok(DeviceObject {
        address,
        state: BluezDeviceState {
            paired: properties.required("Paired")?,
            connected: properties.required("Connected")?,
            trusted: properties.required("Trusted")?,
            blocked: properties.required("Blocked")?,
            wake_allowed: properties.optional("WakeAllowed")?,
        },
        metadata: DeviceMetadata {
            alias: properties.required("Alias")?,
            remote_name: properties.optional("Name")?,
            address_type: properties.address_type()?,
            icon: properties.optional("Icon")?,
            services_resolved: properties.required("ServicesResolved")?,
            legacy_pairing: properties.required("LegacyPairing")?,
            modalias: properties.modalias()?,
            uuids: properties.uuids()?,
        },
        bonded: properties.optional("Bonded").ok().flatten(),
        battery_percentage: battery
            .map(|values| Properties(values).optional("Percentage"))
            .transpose()?
            .flatten(),
        service_data: values.get("ServiceData").and_then(service_data),
    })
}

/// Entries that are not byte arrays are dropped, as `bluer` did.
fn service_data(value: &OwnedVariant) -> Option<HashMap<Uuid, Vec<u8>>> {
    let entries = HashMap::<String, OwnedVariant>::try_from(Variant::try_from(value).ok()?).ok()?;
    Some(
        entries
            .into_iter()
            .filter_map(|(uuid, data)| Some((uuid.parse().ok()?, Vec::<u8>::try_from(data).ok()?)))
            .collect(),
    )
}

struct Properties<'a>(&'a HashMap<String, OwnedVariant>);

impl Properties<'_> {
    fn required<T: Property>(&self, name: &str) -> Result<T> {
        self.optional(name)?
            .with_context(|| format!("missing property {name}"))
    }

    fn optional<T: Property>(&self, name: &str) -> Result<Option<T>> {
        self.0
            .get(name)
            .map(|value| T::decode(value).with_context(|| format!("unexpected type for {name}")))
            .transpose()
    }

    fn address_type(&self) -> Result<String> {
        let value: String = self.required("AddressType")?;
        Ok(value
            .parse::<AddressType>()
            .map_err(|_| anyhow!("unknown address type {value}"))?
            .to_string())
    }

    fn modalias(&self) -> Result<Option<String>> {
        self.optional::<String>("Modalias")?
            .map(|value| {
                value
                    .parse::<Modalias>()
                    .map(modalias_string)
                    .map_err(|error| anyhow!("parse modalias: {error}"))
            })
            .transpose()
    }

    /// Parsed as UUIDs (normalized, deduplicated), then sorted as strings.
    fn uuids(&self) -> Result<Vec<String>> {
        let uuids = self.optional::<Vec<String>>("UUIDs")?.unwrap_or_default();
        let normalized = uuids
            .iter()
            .map(|uuid| {
                let parsed = uuid.parse::<Uuid>();
                Ok(parsed
                    .with_context(|| format!("parse UUID {uuid}"))?
                    .to_string())
            })
            .collect::<Result<BTreeSet<_>>>()?;
        Ok(normalized.into_iter().collect())
    }
}

trait Property: Sized {
    fn decode(value: &OwnedVariant) -> Option<Self>;
}

macro_rules! basic_property {
    ($($type:ty),+) => {$(
        impl Property for $type {
            fn decode(value: &OwnedVariant) -> Option<Self> {
                <$type>::try_from(value).ok()
            }
        }
    )+};
}

basic_property!(bool, u8, u32);

impl Property for String {
    fn decode(value: &OwnedVariant) -> Option<Self> {
        <&str>::try_from(value).ok().map(Into::into)
    }
}

impl Property for Vec<String> {
    fn decode(value: &OwnedVariant) -> Option<Self> {
        Vec::try_from(Variant::try_from(value).ok()?).ok()
    }
}

#[cfg(test)]
mod tests;
