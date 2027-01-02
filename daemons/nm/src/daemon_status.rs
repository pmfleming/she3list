use std::time::{Duration, Instant};

use nm_api::clock::Epoch;
use nm_api::params::NetworksParams;
use nm_api::replies::{NetworksReply, Observed};

use crate::application::Application;
use crate::daemon_runtime::SharedPayloadDemand;
use crate::model::{ConnectivityStatus, NetworkInventory};
use crate::nm::Nm;

pub(crate) mod network_updates;
pub(crate) mod observation;

const SLOW_REFRESH: Duration = Duration::from_millis(500);

/// Another one each time, also after a restart.
pub(crate) fn new_epoch() -> Epoch {
    let name = uuid::Uuid::new_v4().to_string();
    Epoch::try_from(name).expect("the text of a UUID is not empty")
}

#[derive(Default)]
pub(crate) struct SharedPayloads {
    pub(crate) status: Option<Observed>,
    pub(crate) connectivity: Option<ConnectivityStatus>,
    pub(crate) inventory: Option<NetworkInventory>,
    pub(crate) networks: Option<NetworksReply>,
}

/// Reads what is asked for, except the status: only its observation may give that.
pub(crate) fn refresh_payloads(nm: &Nm, asked: SharedPayloadDemand) -> SharedPayloads {
    let started = Instant::now();
    let application = Application::new(nm);
    let connectivity = asked
        .connectivity
        .then(|| nm.connectivity_snapshot())
        .and_then(log_typed_refresh_error);
    let payloads = SharedPayloads {
        status: None,
        connectivity,
        inventory: asked
            .inventory
            .then(|| application.network_inventory())
            .and_then(log_typed_refresh_error),
        networks: asked
            .networks
            .then(|| application.networks(&NetworksParams::default()))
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
        ?asked,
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
