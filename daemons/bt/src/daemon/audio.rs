use std::sync::Arc;

use anyhow::{Context, Result};
use bt_api::{
    audio::{DefaultRouteOutcome, Device, Endpoint, Profile},
    replies::{AudioChangeReply, ErrorCode, ProfileOutcome, Refusal},
};
use tokio::sync::broadcast;

use super::subscription::SharedAudio;
use crate::{api::Answer, audio, pairing::PairingBroker};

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

async fn devices() -> Result<Vec<audio::AudioDevice>, bt_api::ApiError> {
    tokio::task::spawn_blocking(audio::probe)
        .await
        .context("PipeWire audio probe task failed")
        .and_then(std::convert::identity)
        .map_err(|error| ErrorCode::AudioUnavailable.error(format!("{error:#}")))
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

type AudioOperation = Box<dyn FnOnce() -> Result<Option<DefaultRouteOutcome>> + Send>;
type SelectOperation = fn(&str, &str, audio::AudioDevice) -> Option<AudioOperation>;

fn select_default(
    device_key: &str,
    requested_key: &str,
    device: audio::AudioDevice,
) -> Option<AudioOperation> {
    let endpoint = device
        .endpoints
        .iter()
        .find(|node| node.key(device_key) == requested_key)
        .or_else(|| {
            // Preserve old sink/source keys as deterministic compatibility aliases.
            [
                ("sink", device.sink.as_ref()),
                ("source", device.source.as_ref()),
            ]
            .into_iter()
            .find_map(|(kind, node)| {
                (audio::endpoint_key(device_key, kind) == requested_key)
                    .then_some(node)
                    .flatten()
            })
        })?
        .clone();
    Some(Box::new(move || {
        audio::set_default_node(&device, &endpoint).map(Some)
    }))
}

fn select_profile(
    device_key: &str,
    requested_key: &str,
    device: audio::AudioDevice,
) -> Option<AudioOperation> {
    let index = device.available_profile(device_key, requested_key)?.index;
    Some(Box::new(move || {
        audio::set_profile(&device, index).map(|()| None)
    }))
}

pub(super) struct Change {
    pub(super) unavailable: (ErrorCode, &'static str),
    select: SelectOperation,
}

pub(super) const DEFAULT: Change = Change {
    unavailable: (
        ErrorCode::AudioEndpointUnavailable,
        "Bluetooth audio endpoint is not available",
    ),
    select: select_default,
};
pub(super) const PROFILE: Change = Change {
    unavailable: (
        ErrorCode::AudioProfileUnavailable,
        "Bluetooth audio profile is not available",
    ),
    select: select_profile,
};

// An apply failure never persists; a persistence failure never claims that the
// already-applied hardware change was rolled back.
fn apply_then_remember<T>(
    apply: impl FnOnce() -> Result<T>,
    remember: impl FnOnce() -> Result<()>,
) -> Result<(T, Option<String>)> {
    let outcome = apply()?;
    Ok((outcome, remember().err().map(|error| format!("{error:#}"))))
}

/// `persist` is what keeps the choice, if the caller wants it kept.
pub(super) async fn apply_change(
    pairing: &PairingBroker,
    device_key: &str,
    requested_key: &str,
    change: Change,
    persist: Option<impl FnOnce() -> Result<()> + Send + 'static>,
) -> Answer<AudioChangeReply> {
    let gate = crate::task::device_gate(device_key);
    let exclusive = gate.lock_owned().await;
    let operation = devices()
        .await?
        .into_iter()
        .filter(|device| resolved_device_key(pairing, device).as_deref() == Some(device_key))
        .find_map(|device| (change.select)(device_key, requested_key, device));
    let (code, message) = change.unavailable;
    let operation = operation.ok_or_else(|| Refusal::new(code, message))?;
    let remember = persist.is_some();
    let failed = |message| Refusal::new(ErrorCode::AudioOperationFailed, message);
    // Keep both effects and the gate inside a non-abortable worker: disconnecting
    // a caller cannot release serialization while PipeWire is still mutating.
    let (route, persistence_error) = tokio::task::spawn_blocking(move || {
        let _exclusive = exclusive;
        apply_then_remember(operation, || persist.map_or(Ok(()), |persist| persist()))
    })
    .await
    .map_err(|error| failed(error.to_string()))?
    .map_err(|error| failed(format!("{error:#}")))?;
    applied(snapshot(pairing).await, remember, persistence_error, route)
}

// Refresh failure must not hide a successfully applied profile or a failed policy save.
pub(super) fn applied(
    seen: SharedAudio,
    remember: bool,
    persistence_error: Option<String>,
    default_route_outcome: Option<DefaultRouteOutcome>,
) -> Answer<AudioChangeReply> {
    let (audio_devices, refresh_error) = match seen {
        Ok(devices) => (Some(devices), None),
        // Without anything else to say, this is all that the caller learns.
        Err(error) if !remember && default_route_outcome.is_none() => return Err(error.into()),
        Err(error) => (None, Some(error)),
    };
    let profile_outcome = remember.then(|| ProfileOutcome {
        applied: true,
        remembered: persistence_error.is_none(),
        persistence_error,
    });
    Ok(AudioChangeReply {
        audio_devices,
        refresh_error,
        profile_outcome,
        default_route_outcome,
    })
}

pub(super) async fn snapshot(pairing: &PairingBroker) -> SharedAudio {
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
        sink: endpoint_snapshot(&device_key, "sink", device.sink),
        source: endpoint_snapshot(&device_key, "source", device.source),
        device_key,
        active_profile_key,
        profiles,
    })
}

fn endpoint_snapshot(
    device_key: &str,
    kind: &str,
    endpoint: Option<audio::AudioEndpoint>,
) -> Option<Endpoint> {
    endpoint.map(|endpoint| node_snapshot(endpoint, audio::endpoint_key(device_key, kind)))
}

fn node_snapshot(endpoint: audio::AudioEndpoint, key: String) -> Endpoint {
    Endpoint {
        key,
        kind: endpoint.kind,
        codec: endpoint.codec,
        ready: !matches!(endpoint.state.as_str(), "creating" | "error"),
        state: endpoint.state,
        is_default: endpoint.is_default,
    }
}

#[cfg(test)]
mod tests;
