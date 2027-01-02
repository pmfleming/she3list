//! What BlueZ says by itself, and nobody else. This is the one place where the daemon listens.
//!
//! Everybody on the system bus can send a signal to the daemon, and the bus compares only a
//! signal for everybody with what somebody listens to. So every signal is compared here with the
//! name that the bus gave to BlueZ. `bluer` does not do that, and does not say who sent an event:
//! nothing may be learned from its events.
use std::collections::HashMap;

use anyhow::{Context, Result};
use bluer::Address;
use futures::{StreamExt, stream::BoxStream};
use zbus::{
    Connection, MatchRule, Message, MessageStream, ObjectPath, Variant, message::Type,
    names::OwnedUniqueName,
};

use super::{
    disconnect,
    snapshot::objects::{
        ADAPTER_INTERFACE, BATTERY_INTERFACE, DEVICE_INTERFACE, adapter_name, device_path,
    },
};

/// More than a search says while the daemon asks BlueZ something.
const QUEUE: usize = 1024;

#[derive(Debug)]
pub(super) enum Event {
    AdapterAdded,
    AdapterRemoved(String),
    DeviceAdded(String, Address),
    DeviceRemoved(String, Address),
    Device(String, Address, Change),
    Disconnected(disconnect::Report),
    /// Something else that a snapshot reads.
    Other,
}

/// What is different about a device.
#[derive(Debug)]
pub(super) enum Change {
    Rssi(i16),
    /// What it sends to everybody, or how well. A search says this all the time.
    Advertisement,
    Paired(bool),
    Connected(bool),
    Other,
}

/// The one that is BlueZ now. Another one gets another name.
pub(super) async fn bluez(bus: &Connection) -> Result<OwnedUniqueName> {
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    let owner = names.get_name_owner("org.bluez".try_into()?).await;
    owner.context("ask the bus who BlueZ is")
}

/// `bus` is for this alone: whoever does not hear in time holds up its answers too.
pub(super) async fn listen(
    bus: &Connection,
    bluez: &OwnedUniqueName,
) -> Result<BoxStream<'static, Result<Event>>> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(bluez)
        .build()?;
    let signals = MessageStream::for_match_rule(rule, bus, QUEUE.try_into().ok()).await?;
    let events = signals.flat_map(|signal| {
        let events = signal.map_err(Into::into).and_then(|it| read(&it));
        let events = match events {
            Ok(events) => events.into_iter().map(Ok).collect(),
            Err(error) => vec![Err(error)],
        };
        futures::stream::iter(events)
    });
    Ok(events.boxed())
}

/// Nothing if it is about something that the daemon does not show.
fn read(signal: &Message) -> Result<Vec<Event>> {
    let header = signal.header();
    let (Some(path), Some(interface), Some(member)) =
        (header.path(), header.interface(), header.member())
    else {
        return Ok(Vec::new());
    };
    let body = signal.body();
    let events = match (interface.as_str(), member.as_str()) {
        ("org.freedesktop.DBus.ObjectManager", "InterfacesAdded") => body
            .deserialize::<(ObjectPath<'_>, HashMap<&str, HashMap<&str, Variant<'_>>>)>()
            .map(|(path, interfaces)| objects(&path, interfaces.into_keys(), true)),
        ("org.freedesktop.DBus.ObjectManager", "InterfacesRemoved") => body
            .deserialize::<(ObjectPath<'_>, Vec<&str>)>()
            .map(|(path, interfaces)| objects(&path, interfaces.into_iter(), false)),
        ("org.freedesktop.DBus.Properties", "PropertiesChanged") => body
            .deserialize::<(&str, HashMap<&str, Variant<'_>>, Vec<&str>)>()
            .map(|(of, changed, _)| properties(path, of, &changed)),
        (DEVICE_INTERFACE, "Disconnected") => body
            .deserialize::<(&str, &str)>()
            .map(|(reason, text)| disconnected(path, reason, text)),
        _ => return Ok(Vec::new()),
    };
    Ok(events.unwrap_or_else(|error| {
        tracing::warn!(%member, %error, "a signal of BlueZ was not understood");
        Vec::new()
    }))
}

fn objects<'a>(path: &str, interfaces: impl Iterator<Item = &'a str>, added: bool) -> Vec<Event> {
    let event = |interface| match (interface, adapter_name(path), device_path(path)) {
        (ADAPTER_INTERFACE, Some(_), _) if added => Some(Event::AdapterAdded),
        (ADAPTER_INTERFACE, Some(name), _) => Some(Event::AdapterRemoved(name.into())),
        (DEVICE_INTERFACE, _, Some((adapter, address))) if added => {
            Some(Event::DeviceAdded(adapter.into(), address))
        }
        (DEVICE_INTERFACE, _, Some((adapter, address))) => {
            Some(Event::DeviceRemoved(adapter.into(), address))
        }
        (BATTERY_INTERFACE, _, Some(_)) => Some(Event::Other),
        _ => None,
    };
    interfaces.filter_map(event).collect()
}

fn properties(path: &str, interface: &str, changed: &HashMap<&str, Variant<'_>>) -> Vec<Event> {
    let (adapter, address) = match (interface, device_path(path)) {
        (DEVICE_INTERFACE, Some(device)) => device,
        (ADAPTER_INTERFACE, _) | (BATTERY_INTERFACE, Some(_)) => return vec![Event::Other],
        _ => return Vec::new(),
    };
    let change = |(name, value): (&&str, &Variant<'_>)| {
        let yes = || bool::try_from(value).ok();
        let change = match *name {
            "RSSI" => i16::try_from(value).ok().map(Change::Rssi),
            "TxPower" | "ManufacturerData" | "ServiceData" | "AdvertisingData"
            | "AdvertisingFlags" => Some(Change::Advertisement),
            "Paired" => yes().map(Change::Paired),
            "Connected" => yes().map(Change::Connected),
            _ => None,
        };
        let change = change.unwrap_or(Change::Other);
        Event::Device(adapter.into(), address, change)
    };
    changed.iter().map(change).collect()
}

fn disconnected(path: &str, reason: &str, text: &str) -> Vec<Event> {
    let device = device_path(path).into_iter();
    let event = |(adapter, address): (&str, Address)| {
        Event::Disconnected((adapter.into(), address, disconnect::report(reason, text)))
    };
    device.map(event).collect()
}

#[cfg(test)]
mod tests;
