use crate::model::HistoryPage;
use clip_api::{METHODS, STREAMS, VERSION, fixtures};
use serde_json::{Value, json};
#[test]
fn frontend_contract_history_uses_the_live_serde_dto() {
    let f = fixtures::contract_fixture().unwrap();
    let page: HistoryPage = serde_json::from_value(f["history_example"].clone()).unwrap();
    assert_eq!(serde_json::to_value(page).unwrap(), f["history_example"]);
    for path in [
        "/revision",
        "/entries/0/byte_size",
        "/entries/0/kind",
        "/has_more",
    ] {
        let mut bad = f["history_example"].clone();
        *bad.pointer_mut(path).unwrap() = json!({});
        assert!(serde_json::from_value::<HistoryPage>(bad).is_err());
    }
    for name in [
        "clipboard.capture.setPaused",
        "clipboard.selection.publishFiles",
        "clipboard.entries.delete",
    ] {
        assert!(
            f["registry"]["methods"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == name)
        );
    }
    assert!(
        f["registry"]["streams"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "clipboard.operation"
                && v["events"].as_array().unwrap().contains(&json!("progress")))
    );
}

#[test]
fn names_are_unique_and_fixture_matches_registry() {
    for names in [METHODS, STREAMS] {
        shelllist_daemon_core::validate_unique_names(names).expect("unique protocol names");
    }
    // The file itself, before anything is derived from the declarations.
    let checked: Value = serde_json::from_str(include_str!(
        "../../../api/clip/test_support/clip-api-v1.json"
    ))
    .unwrap();
    assert_eq!(checked["version"], VERSION);
    for (section, names) in [("methods", METHODS), ("streams", STREAMS)] {
        let listed = shelllist_daemon_core::fixture_names(&checked, section);
        assert_eq!(listed.expect("fixture registry"), names);
    }
    assert_eq!(checked, fixtures::contract_fixture().unwrap());
}

/// `api/clip/tests/wire.rs` runs with the feature `preserve_order` of `serde_json`, and
/// `daemon/socket/tests/wire_text.rs` compares the same text without it. This is the
/// build that runs, which must not have it.
#[test]
fn the_daemon_is_built_without_preserve_order() {
    assert_eq!(json!({"b": 1, "a": 2}).to_string(), r#"{"a":2,"b":1}"#);
}
