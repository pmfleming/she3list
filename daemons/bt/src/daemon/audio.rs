use std::sync::Arc;

use anyhow::{Context, Result};
use bt_api::{
    audio::{DefaultRouteOutcome, DefaultSet, Device, Endpoint, Profile, ProfileSet, SoundSeen},
    refusals::NoSound,
};
use shelllist_daemon_core::socket::{Answer, Refused, Unknown};
use shelllist_daemon_tokio::frames::{new_ticket, refusal, say};
use tokio::sync::broadcast;

use crate::{audio, pairing::PairingBroker};

/// The thread that watches PipeWire. Dropping it asks the thread to end.
pub(super) struct Monitor {
    stop: Arc<audio::MonitorStop>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Monitor {
    pub(super) fn start(events: broadcast::Sender<()>) -> Result<Self> {
        let stop = Arc::<audio::MonitorStop>::default();
        let thread = watch(events, Arc::clone(&stop))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    /// Returns when the thread has ended.
    pub(super) async fn stop(mut self) {
        self.stop.request();
        if let Some(thread) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.request();
    }
}

fn watch(
    events: broadcast::Sender<()>,
    stop: Arc<audio::MonitorStop>,
) -> Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("bt-pipewire-monitor".into())
        .spawn(move || {
            loop {
                let sender = events.clone();
                let notify = Arc::new(move || drop(sender.send(())));
                let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    audio::monitor(notify, &stop)
                }));
                if stop.requested_within(std::time::Duration::ZERO) {
                    return;
                }
                match ended {
                    Ok(Err(error)) => tracing::warn!(error = %error, error_chain = %format!("{error:#}"), "PipeWire audio monitor is retrying"),
                    Err(_) => tracing::error!("PipeWire audio monitor panicked; rebuilding connection"),
                    Ok(Ok(())) => {}
                }
                // Force a probe/unavailable event even if no globals were removed.
                let _ = events.send(());
                if stop.requested_within(std::time::Duration::from_secs(1)) {
                    return;
                }
            }
        })
        .context("start PipeWire audio monitor thread")
}

async fn devices() -> Result<Vec<audio::AudioDevice>> {
    tokio::task::spawn_blocking(audio::probe)
        .await
        .context("PipeWire audio probe task failed")?
}

fn resolved_device_key(pairing: &PairingBroker, device: &audio::AudioDevice) -> Option<String> {
    match device.address.parse() {
        Ok(address) => {
            (!device.adapter.is_empty()).then(|| pairing.device_key(&device.adapter, address))
        }
        Err(_) => {
            tracing::warn!(
                pipewire_id = device.pipewire_id,
                "PipeWire Bluetooth device has an invalid address"
            );
            None
        }
    }
}

type Apply<T> = Box<dyn FnOnce() -> Result<T> + Send>;
/// Chooses what to do with a device, if it has what was asked for.
type Select<T> = fn(&str, &str, audio::AudioDevice) -> Option<Apply<T>>;

fn select_default(
    device_key: &str,
    requested_key: &str,
    device: audio::AudioDevice,
) -> Option<Apply<DefaultRouteOutcome>> {
    let mut endpoints = device.endpoints.iter();
    let endpoint = endpoints.find(|node| node.key(device_key) == requested_key)?;
    let endpoint = endpoint.clone();
    Some(Box::new(move || {
        audio::set_default_node(&device, &endpoint)
    }))
}

fn select_profile(
    device_key: &str,
    requested_key: &str,
    device: audio::AudioDevice,
) -> Option<Apply<()>> {
    let index = device.available_profile(device_key, requested_key)?.index;
    Some(Box::new(move || audio::set_profile(&device, index)))
}

// An apply failure never persists; a persistence failure never claims that the
// already-applied hardware change was rolled back.
fn apply_then_remember<T>(
    apply: impl FnOnce() -> Result<T>,
    remember: Option<impl FnOnce() -> Result<()>>,
) -> Result<(T, Option<bool>)> {
    let outcome = apply()?;
    let remembered = remember.map(|remember| {
        let saved = remember();
        if let Err(error) = &saved {
            tracing::warn!(error = %format!("{error:#}"), "an audio profile is set and cannot be remembered");
        }
        saved.is_ok()
    });
    Ok((outcome, remembered))
}

/// `remember` is what keeps the choice, if the caller wants it kept.
pub(super) async fn set_profile(
    pairing: &PairingBroker,
    device_key: &str,
    profile_key: &str,
    remember: Option<impl FnOnce() -> Result<()> + Send + 'static>,
) -> Answer<ProfileSet, NoSound> {
    let changed = change(pairing, device_key, profile_key, select_profile, remember);
    let changed = changed.await?;
    Ok(profile_set(changed, snapshot(pairing).await))
}

fn profile_set(((), remembered): ((), Option<bool>), seen: Result<Vec<Device>>) -> ProfileSet {
    ProfileSet {
        remembered,
        devices: after(seen),
    }
}

pub(super) async fn set_default(
    pairing: &PairingBroker,
    device_key: &str,
    endpoint_key: &str,
) -> Answer<DefaultSet, NoSound> {
    let remember = None::<fn() -> Result<()>>;
    let changed = change(pairing, device_key, endpoint_key, select_default, remember);
    let changed = changed.await?;
    Ok(default_set(changed, snapshot(pairing).await))
}

fn default_set(
    (route, _): (DefaultRouteOutcome, Option<bool>),
    seen: Result<Vec<Device>>,
) -> DefaultSet {
    DefaultSet {
        route,
        devices: after(seen),
    }
}

async fn change<T: Send + 'static>(
    pairing: &PairingBroker,
    device_key: &str,
    requested_key: &str,
    select: Select<T>,
    remember: Option<impl FnOnce() -> Result<()> + Send + 'static>,
) -> Answer<(T, Option<bool>), NoSound> {
    let gate = crate::task::device_gate(device_key);
    let exclusive = gate.lock_owned().await;
    let devices = devices().await.map_err(|error| {
        tracing::warn!(error = %format!("{error:#}"), "PipeWire cannot be asked");
        refusal(say(NoSound::Away, "PipeWire is not there"))
    })?;
    let apply = chosen(pairing, devices, device_key, requested_key, select)?;
    applied(apply, remember, exclusive).await
}

fn chosen<T>(
    pairing: &PairingBroker,
    devices: Vec<audio::AudioDevice>,
    device_key: &str,
    requested_key: &str,
    select: Select<T>,
) -> Answer<Apply<T>, NoSound> {
    let apply = devices
        .into_iter()
        .filter(|device| resolved_device_key(pairing, device).as_deref() == Some(device_key))
        .find_map(|device| select(device_key, requested_key, device));
    apply.ok_or(Refused::Said(NoSound::NotAvailable))
}

async fn applied<T: Send + 'static>(
    apply: impl FnOnce() -> Result<T> + Send + 'static,
    remember: Option<impl FnOnce() -> Result<()> + Send + 'static>,
    exclusive: impl Send + 'static,
) -> Answer<(T, Option<bool>), NoSound> {
    // Keep both effects and the gate inside a non-abortable worker: disconnecting
    // a caller cannot release serialization while PipeWire is still mutating.
    let worker = tokio::task::spawn_blocking(move || {
        let _exclusive = exclusive;
        apply_then_remember(apply, remember)
    });
    match worker.await {
        Ok(done) => done.map_err(refusal),
        Err(error) => {
            let ticket = new_ticket();
            tracing::error!(ticket, %error, "a change of the sound broke off");
            Err(Refused::Unknown(Unknown::Broke { ticket }))
        }
    }
}

// The change was made: that this cannot be read takes nothing back.
fn after(seen: Result<Vec<Device>>) -> Option<Vec<Device>> {
    seen.inspect_err(|error| {
        tracing::warn!(error = %format!("{error:#}"), "the sound after a change cannot be read");
    })
    .ok()
}

pub(super) async fn seen(pairing: &PairingBroker) -> SoundSeen {
    match snapshot(pairing).await {
        Ok(devices) => SoundSeen::There(Arc::new(devices)),
        Err(error) => {
            tracing::debug!(error = %format!("{error:#}"), "the sound of the devices is not known");
            SoundSeen::Away
        }
    }
}

async fn snapshot(pairing: &PairingBroker) -> Result<Vec<Device>> {
    let devices = devices().await?.into_iter();
    Ok(devices
        .filter_map(|device| device_snapshot(pairing, device))
        .collect())
}

fn device_snapshot(pairing: &PairingBroker, device: audio::AudioDevice) -> Option<Device> {
    let device_key = resolved_device_key(pairing, &device)?;
    let active_profile_key = device
        .active_profile
        .and_then(|active| {
            device
                .profiles
                .iter()
                .find(|profile| profile.index == active)
        })
        .map(|profile| audio::profile_key(&device_key, &profile.name));
    let profiles = device
        .profiles
        .into_iter()
        .map(|profile| Profile {
            key: audio::profile_key(&device_key, &profile.name),
            label: profile.description,
            mode: profile.mode,
            codec: profile.codec,
            available: profile.available,
            priority: profile.priority,
        })
        .collect::<Vec<_>>();
    Some(Device {
        endpoints: device
            .endpoints
            .into_iter()
            .map(|node| {
                let key = node.key(&device_key);
                node_snapshot(node, key)
            })
            .collect(),
        device_key,
        active_profile_key,
        profiles,
    })
}

fn node_snapshot(endpoint: audio::AudioEndpoint, key: String) -> Endpoint {
    Endpoint {
        key,
        kind: endpoint.kind,
        codec: endpoint.codec,
        state: endpoint.state,
        is_default: endpoint.is_default,
    }
}

#[cfg(test)]
mod tests;
