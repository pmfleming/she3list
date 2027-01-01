//! Made-up messages for tests.
use nm_api::{
    events::{About, Attempt, ConnectEvent, ConnectFailed, Event},
    model::{ConnectPhase, ConnectTargetIdentity, NetworkEntry, NetworkHealthEvent, WifiStatus},
    replies::NetworksReply,
};
use serde::Serialize;
use serde_json::Value;

use crate::contract::shelllist_contract_fixture;
use crate::model::{
    ConnectEnginePath, ConnectResult, ConnectResultExt, ConnectTargetIdentityExt,
    NetworkSnapshotMetadata, NetworkSnapshotMetadataExt, NetworkSnapshotSource,
    example_connect_target,
};

/// What a frontend reads.
pub(crate) fn as_json(value: &impl Serialize) -> Value {
    serde_json::to_value(value).expect("serializable message")
}

pub(crate) fn wifi_status(active: bool) -> WifiStatus {
    WifiStatus {
        active,
        ..shelllist_contract_fixture().status
    }
}

pub(crate) fn wifi_status_at(access_point: &str) -> WifiStatus {
    let mut status = wifi_status(true);
    status.access_point.as_mut().expect("an example").path = access_point.into();
    status
}

pub(crate) fn network(key: &str, strength: u8) -> NetworkEntry {
    let mut network = shelllist_contract_fixture().network;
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

fn target() -> ConnectTargetIdentity {
    ConnectTargetIdentity::from_target(&example_connect_target(false), None)
}

pub(crate) fn connect_progress(request_id: &str) -> Event {
    let data = ConnectEvent::Progress {
        phase: ConnectPhase::Verifying,
        target: target(),
        message: "Verifying Wi-Fi activation".into(),
        candidate: None,
        previous_reason: None,
    };
    Event::new(About::Request(request_id.into()), data)
}

/// A connect that worked and leads to a sign-in page.
pub(crate) fn connect_succeeded(request_id: &str) -> Event {
    let mut result =
        ConnectResult::connected("Example", "connected", ConnectEnginePath::Dbus, None);
    result.suggest_open_portal = true;
    let data = ConnectEvent::Succeeded {
        phase: ConnectPhase::Connected,
        target: target(),
        result: Box::new(result),
    };
    Event::new(About::Request(request_id.into()), data)
}

/// A connect that failed before NetworkManager was asked.
pub(crate) fn connect_failed(request_id: &str) -> Event {
    let failure =
        crate::error::DomainError::validation(crate::error::ErrorOperation::Connect, "bad target");
    let report = crate::error::ErrorReport::from_error(
        &failure.into(),
        crate::error::ErrorOperation::Connect,
    );
    let data = ConnectEvent::Failed(Box::new(ConnectFailed {
        phase: ConnectPhase::Failed,
        target: target(),
        reason: None,
        failure: report.failure(),
        attempt: Attempt::NotTried {
            recovery_prompt: None,
        },
    }));
    Event::new(About::Request(request_id.into()), data)
}

/// A device that lost its connection, which a person is told.
pub(crate) fn failed_health() -> NetworkHealthEvent {
    crate::contract::failed_device()
}
