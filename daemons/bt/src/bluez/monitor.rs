//! Persistent BlueZ subscriptions: property updates never tear down other watches.
use super::{BluezBackend, BluezResultExt};
use crate::log::peer;
use anyhow::{Context, Result};
use bluer::{AdapterEvent, Address, DeviceEvent, DeviceProperty, SessionEvent};
use futures::{
    StreamExt,
    stream::{AbortHandle, Abortable, BoxStream, SelectAll},
};
use std::{collections::HashMap, time::Duration};
use tokio::time::Instant;

enum Event {
    Session(SessionEvent),
    Adapter(String, AdapterEvent),
    Device(String, Address, DeviceEvent),
    Disconnected(Result<super::disconnect::Report>),
    Ended(String),
}

#[derive(Default)]
pub(super) struct Watches {
    streams: SelectAll<BoxStream<'static, Event>>,
    handles: HashMap<String, AbortHandle>,
}

impl Watches {
    fn insert(&mut self, key: String, stream: BoxStream<'static, Event>) {
        if self.handles.contains_key(&key) {
            return;
        }
        let ended = key.clone();
        let (handle, registration) = AbortHandle::new_pair();
        self.handles.insert(key, handle);
        let stream = stream.chain(futures::stream::once(async move { Event::Ended(ended) }));
        self.streams
            .push(Abortable::new(stream, registration).boxed());
    }
    fn remove(&mut self, key: &str) {
        if let Some(handle) = self.handles.remove(key) {
            handle.abort();
        }
    }
    fn remove_adapter(&mut self, name: &str) {
        let prefix = format!("{name}/");
        let keys: Vec<_> = self
            .handles
            .keys()
            .filter(|key| *key == name || key.starts_with(&prefix))
            .cloned()
            .collect();
        for key in keys {
            self.remove(&key);
        }
    }
    async fn device(
        &mut self,
        backend: &BluezBackend,
        adapter: &str,
        address: Address,
    ) -> Result<()> {
        let key = device_key(adapter, address);
        if self.handles.contains_key(&key) {
            return Ok(());
        }
        let device = backend.session.adapter(adapter)?.device(address)?;
        let name = adapter.to_owned();
        let stream = device
            .events()
            .await
            .backend_context("watch BlueZ device")?;
        self.insert(
            key,
            stream
                .map(move |event| Event::Device(name.clone(), address, event))
                .boxed(),
        );
        Ok(())
    }
    async fn adapter(&mut self, backend: &BluezBackend, name: &str) -> Result<()> {
        if self.handles.contains_key(name) {
            return Ok(());
        }
        let adapter = backend.session.adapter(name)?;
        let owned = name.to_owned();
        let stream = adapter
            .events()
            .await
            .backend_context("watch BlueZ adapter")?;
        self.insert(
            name.to_owned(),
            stream
                .map(move |event| Event::Adapter(owned.clone(), event))
                .boxed(),
        );
        for address in adapter.device_addresses().await? {
            if let Err(error) = self.device(backend, name, address).await {
                tracing::debug!(%error, "device disappeared during monitor initialization");
            }
        }
        Ok(())
    }
}

/// When this returns, nothing that BlueZ says is missed any more. [`run`] hears it.
pub(super) async fn begin(backend: &BluezBackend) -> Result<Watches> {
    // First: of another BlueZ that comes before the end of this nothing counts.
    let (bluez, objects) = super::snapshot::objects::ask(&backend.system_bus).await?;
    let mut watches = Watches::default();
    watches.insert(
        "disconnects".into(),
        super::disconnect::listen(&backend.system_bus)
            .await?
            .map(Event::Disconnected)
            .boxed(),
    );
    watches.insert(
        "session".into(),
        backend.session.events().await?.map(Event::Session).boxed(),
    );
    for name in backend.session.adapter_names().await? {
        watches.adapter(backend, &name).await?;
    }
    let paired = super::snapshot::objects::paired(&objects);
    let paired = paired.map(|(adapter, address)| backend.identities.device_key(adapter, address));
    backend.goings.begin(bluez, paired.collect());
    Ok(watches)
}

pub(super) async fn run(backend: &BluezBackend, mut watches: Watches) -> Result<()> {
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
            event = watches.streams.next() => event.context("BlueZ event streams ended")?,
            () = sleep_until(wake) => {
                advertisements.publish(backend, Instant::now());
                continue;
            }
        };
        let advertisement_only = is_advertisement_change(&event);
        handle_event(backend, &mut watches, event).await?;
        if advertisement_only && !advertisements.changed(Instant::now()) {
            continue;
        }
        advertisements.publish(backend, Instant::now());
    }
}

/// Scans deliver RSSI and advertisement payload changes continuously; each one
/// would otherwise rebuild the whole snapshot. Other changes publish at once.
const ADVERTISEMENT_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

fn is_advertisement_change(event: &Event) -> bool {
    matches!(
        event,
        Event::Device(
            _,
            _,
            DeviceEvent::PropertyChanged(
                DeviceProperty::Rssi(_)
                    | DeviceProperty::TxPower(_)
                    | DeviceProperty::ManufacturerData(_)
                    | DeviceProperty::ServiceData(_)
                    | DeviceProperty::AdvertisingData(_)
                    | DeviceProperty::AdvertisingFlags(_)
            )
        )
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

/// How a device whose subscription ended, or which lost an interface, is
/// followed up once BlueZ's current objects are known.
#[derive(Debug, PartialEq, Eq)]
struct DeviceFollowUp {
    /// The device is still exported, so its subscription is kept.
    watch: bool,
    /// The device is gone; its disconnect reason no longer describes a peer.
    forget_history: bool,
    /// The device is not connected, so a missed `Connected=false` must still
    /// retire link readings and Fast Pair attempts.
    disconnected: bool,
}

fn device_follow_up(connection: Option<bool>) -> DeviceFollowUp {
    match connection {
        Some(connected) => DeviceFollowUp {
            watch: true,
            forget_history: false,
            disconnected: !connected,
        },
        None => DeviceFollowUp {
            watch: false,
            forget_history: true,
            disconnected: true,
        },
    }
}

/// The per-device watch a subscription key names, if any. Session, disconnect
/// and adapter subscriptions have no per-object recovery.
fn ended_device(key: &str) -> Option<(&str, Address)> {
    let (adapter, address) = key.split_once('/')?;
    Some((adapter, address.parse().ok()?))
}

fn device_key(adapter: &str, address: Address) -> String {
    format!("{adapter}/{address}")
}

async fn handle_event(backend: &BluezBackend, watches: &mut Watches, event: Event) -> Result<()> {
    match event {
        Event::Session(SessionEvent::AdapterAdded(name)) => {
            backend.goings.an_adapter_changed();
            watches.adapter(backend, &name).await?;
        }
        Event::Session(SessionEvent::AdapterRemoved(name)) => {
            backend.goings.an_adapter_changed();
            backend.disconnects.lock().await.remove(&name, None);
            backend.link_signals.lock().await.invalidate(&name, None);
            watches.remove_adapter(&name);
            // The next adapter of that name may be another one.
            backend.stop_discovery(Some(&name)).await;
        }
        Event::Adapter(name, AdapterEvent::DeviceAdded(address)) => {
            record_discovered_device(backend, &name, address).await;
            if let Err(error) = watches.device(backend, &name, address).await {
                tracing::debug!(%error, "new device disappeared before monitoring");
            }
        }
        Event::Adapter(name, AdapterEvent::DeviceRemoved(address)) => {
            if reconcile_device(backend, watches, &name, address).await? {
                let device_key = backend.identities.device_key(&name, address);
                backend.goings.heard_gone(&device_key);
            }
        }
        Event::Device(adapter, address, DeviceEvent::PropertyChanged(property)) => {
            handle_property(backend, &adapter, address, property).await;
        }
        Event::Disconnected(report) => record_disconnect(backend, &watches.handles, report?).await,
        Event::Ended(key) => {
            if let Some((adapter, address)) = ended_device(&key) {
                reconcile_device(backend, watches, adapter, address).await?;
            } else {
                watches.remove(&key);
                // Recover an unexpectedly ended subscription, not every property change.
                anyhow::bail!("BlueZ subscription ended: {key}");
            }
        }
        _ => {}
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
    watched: &HashMap<String, AbortHandle>,
    (adapter, address, report): super::disconnect::Report,
) {
    // Ignore removed/unknown peers; never create identities from diagnostics.
    if watched.contains_key(&device_key(&adapter, address)) {
        let key = backend.identities.device_key(&adapter, address);
        tracing::info!(device_key = %key, reason = ?report.reason, "BlueZ device disconnected");
        backend
            .disconnects
            .lock()
            .await
            .record(adapter, address, report);
    }
}

/// bluer ends a device stream, and reports `DeviceRemoved`, for any interface
/// removed from the device path (Battery1 at disconnect, for example). Only a
/// device BlueZ no longer exports loses its watch and disconnect history. Gives whether it is one.
async fn reconcile_device(
    backend: &BluezBackend,
    watches: &mut Watches,
    adapter: &str,
    address: Address,
) -> Result<bool> {
    let key = device_key(adapter, address);
    watches.remove(&key);
    // Subscribe before reading so a change after the read is still delivered.
    if let Err(error) = watches.device(backend, adapter, address).await {
        tracing::debug!(%error, "could not re-arm BlueZ device watch");
    }
    let objects = super::snapshot::objects::fetch(&backend.system_bus).await?;
    let follow_up = device_follow_up(super::snapshot::objects::device_connection(
        &objects, adapter, address,
    ));
    if !follow_up.watch {
        watches.remove(&key);
    }
    if follow_up.forget_history {
        backend
            .disconnects
            .lock()
            .await
            .remove(adapter, Some(address));
    }
    if follow_up.disconnected {
        backend
            .link_signals
            .lock()
            .await
            .invalidate(adapter, Some(address));
        if let Some(provider) = &backend.providers.fast_pair {
            provider.note_connection_change(address, false).await;
        }
    }
    let device_key = backend.identities.device_key(adapter, address);
    // This line says which two names in the log are the same device.
    tracing::debug!(%device_key, peer = %peer(address), ?follow_up, "BlueZ device subscription reconciled");
    Ok(follow_up.forget_history)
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

async fn handle_property(
    backend: &BluezBackend,
    adapter: &str,
    address: Address,
    property: DeviceProperty,
) {
    // Do not log arbitrary names/manufacturer data from device properties.
    match property {
        DeviceProperty::Rssi(rssi) => {
            backend
                .observations
                .lock()
                .await
                .record(adapter, address, Some(rssi))
        }
        DeviceProperty::Paired(paired) => {
            if paired {
                // At once: what is set for it may be saved before the next snapshot.
                let device_key = backend.identities.promote_device(adapter, address);
                backend.goings.saw_paired(&device_key);
            } else {
                backend
                    .disconnects
                    .lock()
                    .await
                    .remove(adapter, Some(address));
            }
            if let Some(provider) = &backend.providers.fast_pair {
                provider.note_pairing(adapter, address, paired).await;
            }
        }
        DeviceProperty::Connected(connected) => {
            backend
                .link_signals
                .lock()
                .await
                .invalidate(adapter, Some(address));
            if let Some(provider) = &backend.providers.fast_pair {
                provider.note_connection_change(address, connected).await;
            }
            let device_key = backend.identities.device_key(adapter, address);
            tracing::info!(%device_key, peer = %peer(address), connected, "BlueZ device connection changed");
        }
        DeviceProperty::ServicesResolved(resolved) => {
            tracing::debug!(peer = %peer(address), resolved, "BlueZ device services changed");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
