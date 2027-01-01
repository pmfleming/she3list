use std::time::{Duration, Instant};

use nm_api::events::{ConnectivityEvent, Data, InventoryEvent, NetworksEvent, StatusEvent};
use nm_api::registry::Stream;
use nm_api::replies::{NetworksReply, StatusReading};
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::{Application, NetworksRequest};
use crate::daemon_event::{publish, request_event, subscription_event};
use crate::model::{ConnectivityStatus, NetworkInventory};
use crate::nm::Nm;

pub(crate) mod network_updates;
pub(crate) mod observation;
use network_updates::NetworkUpdates;

const SLOW_REFRESH: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct SharedPayloads {
    pub(crate) status: Option<StatusReading>,
    pub(crate) connectivity: Option<ConnectivityStatus>,
    pub(crate) inventory: Option<NetworkInventory>,
    pub(crate) networks: Option<NetworksReply>,
}

pub(crate) struct SubscriptionState {
    id: String,
    owner: Option<String>,
    streams: Vec<Stream>,
    emitter: SignalEmitter<'static>,
    last: SharedPayloads,
    networks: NetworkUpdates,
}

impl SubscriptionState {
    pub(crate) fn new(
        id: String,
        owner: Option<String>,
        streams: Vec<Stream>,
        emitter: SignalEmitter<'static>,
    ) -> Self {
        Self {
            id,
            owner,
            streams,
            emitter,
            last: SharedPayloads::default(),
            networks: NetworkUpdates::default(),
        }
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn watches(&self, stream: Stream) -> bool {
        !self.emitter.is_closed() && self.streams.contains(&stream)
    }

    pub(crate) fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }

    pub(crate) fn emit_external(&self, request_id: &str, data: Data) {
        publish(&self.emitter, request_event(request_id, data));
    }

    pub(crate) fn emit_changes(&mut self, payloads: &SharedPayloads) {
        if self.emitter.is_closed() {
            return;
        }
        if self.watches(Stream::WifiStatus)
            && let Some(status) = news(&mut self.last.status, &payloads.status)
        {
            self.emit(StatusEvent::Changed { status });
        }
        if self.watches(Stream::NetworkConnectivity) {
            let previous = self.last.connectivity.as_ref().map(|status| status.state);
            if let Some(connectivity) = news(&mut self.last.connectivity, &payloads.connectivity) {
                tracing::info!(
                    subscription_id = self.id,
                    previous_state = previous.map_or("unavailable", |state| state.as_str()),
                    connectivity_state = connectivity.state.as_str(),
                    connectivity_code = connectivity.code,
                    captive_portal = connectivity.captive_portal,
                    full = connectivity.full,
                    "emitting NetworkManager connectivity transition"
                );
                self.emit(ConnectivityEvent::Changed { connectivity });
            }
        }
        if self.watches(Stream::NetworkInventory)
            && let Some(inventory) = news(&mut self.last.inventory, &payloads.inventory)
        {
            self.emit(InventoryEvent::Changed { inventory });
        }
        if self.watches(Stream::WifiNetworks)
            && let Some(networks) = &payloads.networks
            && let Some(delta) = self.networks.project(networks)
        {
            self.emit(NetworksEvent::Changed(delta));
        }
    }

    fn emit(&self, data: impl Into<Data>) {
        publish(&self.emitter, subscription_event(&self.id, data));
    }
}

/// What was read now, if it is not what was sent last; it becomes what was sent last.
fn news<T: Clone + PartialEq>(last: &mut Option<T>, now: &Option<T>) -> Option<T> {
    if now.is_none() || last == now {
        return None;
    }
    last.clone_from(now);
    now.clone()
}

pub(crate) fn refresh_payloads(
    nm: &Nm,
    need_connectivity: bool,
    need_inventory: bool,
    need_networks: bool,
) -> SharedPayloads {
    let started = Instant::now();
    let application = Application::new(nm);
    let connectivity = need_connectivity
        .then(|| nm.connectivity_snapshot())
        .and_then(log_typed_refresh_error);
    let payloads = SharedPayloads {
        // Only the runtime-owned status capture may populate this projection.
        status: None,
        connectivity,
        inventory: need_inventory
            .then(|| application.network_inventory())
            .and_then(log_typed_refresh_error),
        networks: need_networks
            .then(|| {
                application
                    .networks(NetworksRequest::new(false, false, Duration::from_secs(10)))
                    .map(|result| NetworksReply {
                        networks: result.networks,
                        snapshot: result.snapshot,
                    })
            })
            .and_then(log_typed_refresh_error),
    };
    let elapsed = started.elapsed();
    // Clients refresh every few seconds: only a slow refresh is news.
    if elapsed >= SLOW_REFRESH {
        tracing::info!(
            elapsed_ms = elapsed.as_millis(),
            "slow NetworkManager status refresh"
        );
    }
    tracing::trace!(
        need_connectivity,
        need_inventory,
        need_networks,
        status_available = payloads.status.is_some(),
        connectivity_available = payloads.connectivity.is_some(),
        inventory_available = payloads.inventory.is_some(),
        networks_available = payloads.networks.is_some(),
        connectivity_state = payloads
            .connectivity
            .as_ref()
            .map_or("unavailable", |status| status.state.as_str()),
        elapsed_ms = elapsed.as_millis(),
        "refreshed shared NetworkManager subscription payloads"
    );
    payloads
}

fn log_typed_refresh_error<T>(result: anyhow::Result<T>) -> Option<T> {
    result
        .inspect_err(|error| {
            tracing::warn!(error = %crate::error::err_chain(error), "shared subscription refresh failed");
        })
        .ok()
}
