//! Offline bt-api contract fixture assembled from the live serializers.
use anyhow::Context;
use serde_json::{Value, json};
use shelllist_daemon_core::{Correlation, wire::Event};

use crate::{api, model, protocol};

/// Fixture payload examples use the same canonical constructors as live signals.
pub fn contract_fixture() -> anyhow::Result<Value> {
    fixture_from(include_str!("../../test_support/bt-api-v1.json"))
}

fn fixture_from(encoded: &str) -> anyhow::Result<Value> {
    let mut fixture: Value = serde_json::from_str(encoded).context("parse protocol fixture")?;
    if let Some(devices) = fixture
        .pointer_mut("/snapshot/data/snapshot/devices")
        .and_then(Value::as_array_mut)
    {
        devices.iter_mut().try_for_each(derive_icon_id)?;
    }
    for example in fixture
        .as_object_mut()
        .context("protocol fixture must be an object")?
        .values_mut()
    {
        canonicalize_example(example)?;
    }
    fixture["operation_ordering"] = super::operation::ordering_fixture();
    fixture["operation_event"]["data"] = fixture["operation_ordering"]["completed"].clone();
    fixture["snapshot_ordering"] = super::subscription::snapshot_ordering_fixture()?;
    fixture["snapshot"]["data"]["state"] =
        fixture["snapshot_ordering"]["old_read"]["data"]["state"].clone();
    fixture["audio_snapshot"]["data"]["state"] =
        fixture["snapshot_ordering"]["audio_read"]["data"]["state"].clone();
    fixture["version"] = json!(protocol::VERSION);
    fixture["registry"] = protocol::registry();
    Ok(fixture)
}

fn derive_icon_id(device: &mut Value) -> anyhow::Result<()> {
    let battery: Vec<model::Battery> =
        serde_json::from_value(device["battery"].clone()).context("fixture batteries")?;
    let services: Vec<model::Service> =
        serde_json::from_value(device["services"].clone()).context("fixture services")?;
    device["icon_id"] = json!(model::icon_id(
        device["device_type"].as_str().unwrap_or_default(),
        device["icon"].as_str(),
        &battery,
        &services
    ));
    Ok(())
}

fn canonicalize_example(example: &mut Value) -> anyhow::Result<()> {
    if example["ok"] == true {
        *example = api::success(example["data"].take());
    } else if let (Some(stream), Some(event), Some(id)) = (
        example["stream"].as_str(),
        example["event"].as_str(),
        example["subscription_id"].as_str(),
    ) {
        *example = Event::new(
            protocol::IDENTITY,
            stream,
            event,
            Correlation::Subscription(id),
            example["data"].clone(),
        )
        .into_value()
        .context("serialize protocol event fixture")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::contract_fixture;
    use crate::protocol::{VERSION, registry};

    #[test]
    fn operation_fixture_keeps_status_read_only_and_owner_identity_private() {
        use shelllist_daemon_tokio::CorrelationPolicy;

        let fixture = contract_fixture().unwrap();
        let ordering = &fixture["operation_ordering"];
        let method = fixture["registry"]["methods"]
            .as_array()
            .unwrap()
            .iter()
            .find(|method| method["name"] == "bluetooth.operation.status")
            .unwrap();
        assert_eq!(method["response_key"], "operation_status");
        assert_eq!(method["cancellable"], false);
        assert_eq!(
            ordering["status"]["data"]["operation_status"],
            fixture["operation_event"]["data"]
        );
        assert!(
            crate::client::BluetoothCorrelation
                .operation_id(&ordering["status"])
                .is_none(),
            "a status read must not register another accepted-work route"
        );
        for name in [
            "queued",
            "started",
            "progress",
            "completed",
            "failed",
            "cancelled",
        ] {
            let operation = &ordering[name];
            assert!(
                operation.get("owner").is_none(),
                "{name} leaks owner identity"
            );
            assert_eq!(operation["request_id"], ordering["queued"]["request_id"]);
            let revision = operation["revision"].as_u64().unwrap();
            assert!((1..=(1_u64 << 53) - 1).contains(&revision));
        }
    }

    #[test]
    fn frozen_fixture_matches_the_live_serializers_and_registry() {
        let fixture = contract_fixture().unwrap();
        if std::env::var_os("BT_DAEMON_UPDATE_CONTRACT_FIXTURE").is_some() {
            std::fs::write(
                "test_support/bt-api-v1.json",
                format!("{}\n", serde_json::to_string_pretty(&fixture).unwrap()),
            )
            .unwrap();
            return;
        }
        let frozen: serde_json::Value =
            serde_json::from_str(include_str!("../../test_support/bt-api-v1.json")).unwrap();
        assert_eq!(fixture, frozen);
        assert_eq!(fixture["version"], VERSION);
        assert_eq!(fixture["registry"], registry());
    }
}
