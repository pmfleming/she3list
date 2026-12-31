use app_api::{
    fixtures,
    model::{HistorySummary, OperationResult, ResourceHistoryPoint, ResourceUsage},
    replies::ErrorCode,
};
use serde::Deserialize;
use serde_json::{Value, json};
#[test]
fn frontend_contract_owned_types_and_partial_launch_semantics() {
    let mut f = fixtures::contract_fixture().unwrap();
    let checked: Value = serde_json::from_str(include_str!(
        "../../../api/app/test_support/app-api-v1.json"
    ))
    .unwrap();
    assert_eq!(
        checked, f,
        "fixtures must be checked, not silently repaired"
    );
    let operation =
        OperationResult::deserialize(&f["operation_outcome"]["partial_success_example"]).unwrap();
    assert_eq!(operation.status, "completed");
    assert_eq!(operation.launch_backend.as_deref(), Some("uwsm-app"));
    let placement = operation.placement.unwrap();
    assert_eq!(
        placement.status,
        app_api::model::PlacementStatus::Unavailable
    );
    assert_eq!(placement.workspace_id, "3");
    assert_eq!(
        f["operation_outcome"]["placement_statuses"],
        json!(["pending", "placed", "unavailable", "failed"])
    );
    let mut resource = fixtures::resource_contract_fixture().unwrap();
    ResourceUsage::deserialize(&resource["current"]).unwrap();
    ResourceHistoryPoint::deserialize(&resource["history_point"]).unwrap();
    HistorySummary::deserialize(&resource["summary"]).unwrap();
    let mut bad = f["operation_outcome"]["partial_success_example"].take();
    bad["placement"]["status"] = json!(false);
    assert!(serde_json::from_value::<OperationResult>(bad).is_err());
    let mut bad = resource["current"].take();
    bad["cpu_percent"] = json!({});
    assert!(serde_json::from_value::<ResourceUsage>(bad).is_err());
    let replies = fixtures::reply_contract_fixture();
    for kind in ["subscription", "operation"] {
        assert_eq!(replies[format!("cancel-{kind}")]["data"]["kind"], kind);
    }
    assert_eq!(
        replies["subscribe"]["data"]["subscription"]["id"],
        "subscription-example"
    );
    for code in ErrorCode::ALL {
        let reply = &replies["errors"][code.as_str()];
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"]["code"], code.as_str());
    }
}

/// `api/app/tests/wire.rs` compares the same text with the feature `preserve_order` of
/// `serde_json`. This is the build that runs, which must not have it.
#[test]
fn the_text_of_every_message_is_the_same_without_preserve_order() {
    assert_eq!(json!({"b": 1, "a": 2}).to_string(), r#"{"a":2,"b":1}"#);
    let ours: String = fixtures::messages()
        .iter()
        .map(|(name, message)| format!("{name}\t{message}\n"))
        .collect();
    for (ours, frozen) in ours.lines().zip(fixtures::FROZEN_TEXT.lines()) {
        assert_eq!(ours, frozen);
    }
    assert_eq!(ours, fixtures::FROZEN_TEXT);
}
