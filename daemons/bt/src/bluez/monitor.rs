//! Hears what BlueZ says, and has the state told anew.
use super::{
    BluezBackend,
    signals::{self, Change, Event},
    snapshot::objects,
};
use crate::log::peer;
use anyhow::{Context, Result, ensure};
use bluer::Address;
use futures::{StreamExt, stream::BoxStream};
use std::{collections::HashSet, time::Duration};
use tokio::time::Instant;

pub(super) struct Hearing {
    events: BoxStream<'static, Result<Event>>,
    /// The devices that BlueZ has, as far as was heard, each with the name of its adapter.
    devices: HashSet<(String, Address)>,
}

/// When this returns, nothing that BlueZ says is missed any more. [`run`] hears it.
pub(super) async fn begin(backend: &BluezBackend) -> Result<Hearing> {
    let bluez = signals::bluez(&backend.system_bus).await?;
    let bus = zbus::Connection::system().await;
    let bus = bus.context("open the system bus to hear BlueZ")?;
    let events = signals::listen(&bus, &bluez).await?;
    let (answered, objects) = objects::ask(&backend.system_bus).await?;
    ensure!(answered == bluez.as_str(), "BlueZ is another one now");
    let paired = objects::paired(&objects);
    let paired = paired.map(|(adapter, address)| backend.identities.device_key(adapter, address));
    backend.goings.begin(answered, paired.collect());
    let devices = objects.iter().filter_map(|(path, interfaces)| {
        interfaces.get(objects::DEVICE_INTERFACE)?;
        let (adapter, address) = objects::device_path(path)?;
        Some((adapter.to_owned(), address))
    });
    let devices = devices.collect();
    Ok(Hearing { events, devices })
}

pub(super) async fn run(backend: &BluezBackend, mut hearing: Hearing) -> Result<()> {
    let mut advertisements = AdvertisementRefresh::default();
    loop {
        // An observation expiring or a held advertisement change both republish.
        let expiry = backend.observations.lock().await.next_expiry();
        let wake = expiry
            .map(Instant::from)
            .into_iter()
            .chain(advertisements.deadline())
            .min();
        let event = tokio::select! {
            event = hearing.events.next() => event.context("the bus has gone")??,
            () = sleep_until(wake) => {
                advertisements.publish(backend, Instant::now());
                continue;
            }
        };
        let advertisement_only = is_advertisement_change(&event);
        handle_event(backend, &mut hearing.devices, event).await?;
        if advertisement_only && !advertisements.changed(Instant::now()) {
            continue;
        }
        advertisements.publish(backend, Instant::now());
    }
}

/// Scans deliver RSSI and advertisement payload changes continuously; each one
/// would otherwise rebuild the whole snapshot. Other changes publish at once.
const ADVERTISEMENT_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

const fn is_advertisement_change(event: &Event) -> bool {
    matches!(
        event,
        Event::Device(_, _, Change::Rssi(_) | Change::Advertisement)
    )
}

#[derive(Default)]
struct AdvertisementRefresh {
    last_published: Option<Instant>,
    pending: bool,
}

impl AdvertisementRefresh {
    /// Whether an advertisement-only change may publish now. Otherwise it is
    /// held until `deadline`, and any earlier publication carries it.
    fn changed(&mut self, now: Instant) -> bool {
        let throttled = self
            .last_published
            .is_some_and(|last| now < last + ADVERTISEMENT_REFRESH_INTERVAL);
        self.pending |= throttled;
        !throttled
    }

    fn deadline(&self) -> Option<Instant> {
        self.last_published
            .filter(|_| self.pending)
            .map(|last| last + ADVERTISEMENT_REFRESH_INTERVAL)
    }

    fn published(&mut self, now: Instant) {
        self.last_published = Some(now);
        self.pending = false;
    }

    fn publish(&mut self, backend: &BluezBackend, now: Instant) {
        self.published(now);
        let _ = backend.changes.send(());
    }
}

async fn handle_event(
    backend: &BluezBackend,
    devices: &mut HashSet<(String, Address)>,
    event: Event,
) -> Result<()> {
    match event {
        Event::AdapterAdded => backend.goings.an_adapter_changed(),
        Event::AdapterRemoved(name) => {
            backend.goings.an_adapter_changed();
            devices.retain(|(adapter, _)| *adapter != name);
            backend.disconnects.lock().await.remove(&name, None);
            backend.link_signals.lock().await.invalidate(&name, None);
            // The next adapter of that name may be another one.
            backend.stop_discovery(Some(&name)).await;
        }
        Event::DeviceAdded(adapter, address) => {
            record_discovered_device(backend, &adapter, address).await;
            devices.insert((adapter, address));
        }
        Event::DeviceRemoved(adapter, address) => {
            device_removed(backend, &adapter, address).await?;
            devices.remove(&(adapter, address));
        }
        Event::Device(adapter, address, change) => {
            handle_change(backend, &adapter, address, change).await?;
        }
        Event::Disconnected((adapter, address, report)) => {
            let device = (adapter, address);
            // Ignore removed/unknown peers; never create identities from diagnostics.
            if devices.contains(&device) {
                record_disconnect(backend, device.0, address, report).await;
            }
        }
        Event::Other => {}
    }
    Ok(())
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => futures::future::pending().await,
    }
}

async fn record_disconnect(
    backend: &BluezBackend,
    adapter: String,
    address: Address,
    report: bt_api::model::DeviceDisconnect,
) {
    let key = backend.identities.device_key(&adapter, address);
    tracing::info!(device_key = %key, reason = ?report.reason, "BlueZ device disconnected");
    let mut disconnects = backend.disconnects.lock().await;
    disconnects.record(adapter, address, report);
}

async fn device_removed(backend: &BluezBackend, adapter: &str, address: Address) -> Result<()> {
    let objects = objects::fetch(&backend.system_bus).await?;
    if objects::device_connection(&objects, adapter, address).is_some() {
        // It is there again, and that is said next.
        return Ok(());
    }
    let device = Some(address);
    backend.disconnects.lock().await.remove(adapter, device);
    (backend.link_signals.lock().await).invalidate(adapter, device);
    if let Some(provider) = &backend.providers.fast_pair {
        provider.note_connection_change(address, false).await;
    }
    let device_key = backend.identities.device_key(adapter, address);
    // This line says which two names in the log are the same device.
    tracing::debug!(%device_key, peer = %peer(address), "BlueZ has removed a device");
    backend.goings.heard_gone(&device_key);
    Ok(())
}

async fn record_discovered_device(backend: &BluezBackend, name: &str, address: Address) {
    // InterfacesAdded is a real observation; discovery-start enumeration is not.
    let Ok(adapter) = backend.session.adapter(name) else {
        return;
    };
    if !adapter.is_discovering().await.unwrap_or(false) {
        return;
    }
    let rssi = match adapter.device(address) {
        Ok(device) => device.rssi().await.ok().flatten(),
        Err(_) => None,
    };
    backend
        .observations
        .lock()
        .await
        .record(name, address, rssi);
}

async fn handle_change(
    backend: &BluezBackend,
    adapter: &str,
    address: Address,
    change: Change,
) -> Result<()> {
    match change {
        Change::Rssi(rssi) => {
            let mut observations = backend.observations.lock().await;
            observations.record(adapter, address, Some(rssi));
        }
        Change::Paired(paired) => {
            // A device is written down when it is paired. That is taken from an answer of
            // BlueZ and never from a signal. At once: what is set for it may be saved before the
            // next snapshot.
            if paired {
                let device = backend.session.adapter(adapter)?.device(address)?;
                if !device.is_paired().await.unwrap_or(false) {
                    return Ok(());
                }
                let device_key = backend.identities.promote_device(adapter, address);
                backend.goings.saw_paired(&device_key);
            } else {
                let mut disconnects = backend.disconnects.lock().await;
                disconnects.remove(adapter, Some(address));
            }
            if let Some(provider) = &backend.providers.fast_pair {
                provider.note_pairing(adapter, address, paired).await;
            }
        }
        Change::Connected(connected) => {
            (backend.link_signals.lock().await).invalidate(adapter, Some(address));
            if let Some(provider) = &backend.providers.fast_pair {
                provider.note_connection_change(address, connected).await;
            }
            let device_key = backend.identities.device_key(adapter, address);
            tracing::info!(%device_key, peer = %peer(address), connected, "BlueZ device connection changed");
        }
        Change::Advertisement | Change::Other => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
