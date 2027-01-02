//! Made-up messages for tests.
use nm_api::clock::Revision;
use nm_api::events::{Attempt, ConnectFailed, ConnectProgress, ConnectStep, HealthNews};
use nm_api::examples;
use nm_api::model::{ConnectPhase, NetworkEntry, NetworkHealthEvent, WifiStatus};
use nm_api::refusals::{Failure, Problem};
use nm_api::replies::NetworksReply;
use shelllist_daemon_core::socket::Refused;

use crate::model::{
    ConnectEnginePath, ConnectResult, ConnectResultExt, NetworkSnapshotMetadata,
    NetworkSnapshotMetadataExt, NetworkSnapshotSource,
};

pub(crate) fn wifi_status(active: bool) -> WifiStatus {
    WifiStatus {
        active,
        ..examples::status()
    }
}

pub(crate) fn wifi_status_at(access_point: &str) -> WifiStatus {
    let mut status = wifi_status(true);
    status.access_point.as_mut().expect("an example").path = access_point.into();
    status
}

pub(crate) fn network(key: &str, strength: u8) -> NetworkEntry {
    let mut network = examples::network();
    network.key = key.into();
    network.access_point.strength = strength;
    network
}

pub(crate) fn networks(networks: Vec<NetworkEntry>) -> NetworksReply {
    NetworksReply {
        networks,
        snapshot: NetworkSnapshotMetadata::live(NetworkSnapshotSource::NetworkManager),
    }
}

pub(crate) fn connect_begun() -> ConnectProgress {
    ConnectProgress {
        revision: Revision::FIRST,
        target: examples::target(),
        step: ConnectStep::Accepted,
    }
}

pub(crate) fn connect_verifying() -> ConnectStep {
    ConnectStep::Connecting {
        phase: ConnectPhase::Verifying,
        candidate: None,
        previous_reason: None,
    }
}

/// A connect that worked and leads to a sign-in page.
pub(crate) fn connect_succeeded() -> ConnectStep {
    let mut result =
        ConnectResult::connected("Example", "connected", ConnectEnginePath::Dbus, None);
    result.suggest_open_portal = true;
    ConnectStep::Connected(Box::new(result))
}

/// A connect that failed before NetworkManager was asked.
pub(crate) fn connect_failed() -> ConnectStep {
    ConnectStep::Failed(Box::new(ConnectFailed {
        reason: None,
        failure: Failure {
            why: Refused::Said(Problem::NotFound),
            reason: None,
        },
        attempt: Attempt::NotTried {
            recovery_prompt: None,
        },
    }))
}

/// A device that lost its connection, which a person is told.
pub(crate) fn failed_health() -> NetworkHealthEvent {
    match examples::health() {
        HealthNews::Changed(event) => *event,
        HealthNews::Listening => unreachable!("the example is a change"),
    }
}
