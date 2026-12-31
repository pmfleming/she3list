use anyhow::{Context, Result};
use app_api::{
    API, WireError, fixtures,
    methods::{self, Method},
    read_result, replies,
};
use serde_json::{Value, json};

use super::support::{Session, call};

/// What a caller reads from a live reply, written again: nothing may be lost.
fn again(method: Method, text: &str) -> Result<String, WireError> {
    macro_rules! reply {
        ($($name:ident)*) => {
            match method {
                $(Method::$name => methods::$name::reply(read_result::<methods::$name>(API, text)?),)*
            }
        };
    }
    let reply = reply!(Catalog Query Revision History EnergyOverview Refresh Execute OperationStatus UpdateSettings Persistence ChoosePersistence);
    Ok(replies::success(reply).to_string())
}

#[tokio::test]
async fn every_declared_method_reaches_its_typed_handler_on_the_private_bus() -> Result<()> {
    let mut session = Session::start(true).await?;
    let proxy = session.proxy().await?;
    let registry = app_api::registry();
    let replies = fixtures::reply_contract_fixture();
    let frozen: Value = serde_json::from_str(include_str!(
        "../../../../api/app/test_support/app-api-v1.json"
    ))?;
    assert_eq!(registry, frozen["registry"]);
    assert_eq!(fixtures::contract_fixture()?, frozen);
    let events = fixtures::event_contract_fixture();
    assert_eq!(events["gap"]["event"], "gap");
    assert_eq!(events["gap"]["stream"], app_api::stream::OPERATION);
    assert_eq!(events["gap"]["data"]["dropped_events"], "4");
    assert_eq!(events["gap"]["subscription_id"], "subscription-example");
    assert!(events["gap"].get("dropped_events").is_none());
    // The producer fixture feeds full-width hashes through the live constructors.
    // Every revision on the wire must survive a JavaScript Number round trip.
    for event in events.as_object().unwrap().values() {
        for (key, value) in event["data"].as_object().unwrap() {
            if key.ends_with("revision") {
                let revision = value.as_u64().context("numeric revision")?;
                assert!(revision < (1_u64 << 53), "{key}: {revision}");
                assert_eq!(revision as f64 as u64, revision);
            }
        }
    }
    shelllist_daemon_core::validate_unique_names(app_api::METHODS).map_err(anyhow::Error::msg)?;
    // On a busy disk the history can come later than the daemon.
    tokio::time::timeout(super::support::DEADLINE, async {
        loop {
            let now = call(&proxy, "applications.persistence", json!({})).await?;
            if now["data"]["persistence"]["state"] == "ready" {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await??;
    let mut operation_id = String::new();
    for entry in registry["methods"].as_array().context("method registry")? {
        let name = entry["name"].as_str().context("wire name")?;
        let method = Method::parse(name).context("declared method")?;
        let example = &replies[name];
        assert_eq!(example["protocol"], app_api::NAME);
        assert_eq!(example["version"], app_api::VERSION);
        assert_eq!(example["ok"], true, "{name}: {example}");
        assert!(
            example["data"].get(method.response_key()).is_some(),
            "{name}: {example}"
        );
        let mut params = entry["params_example"].clone();
        if params.get("target_id").is_some() {
            params["target_id"] = json!("ok.desktop");
        }
        if method == Method::Execute {
            // Only the temporary fake launcher, never the desktop or placement effects.
            params["action"] = json!("launch");
            params["expected_revision"] = Value::Null;
            params["workspace_id"] = Value::Null;
        }
        if method == Method::OperationStatus {
            params["operation_id"] = json!(operation_id);
        }
        let text: String = proxy.call("Call", &(name, params.to_string())).await?;
        if method == Method::ChoosePersistence {
            // Nothing is wrong with the database, so there is nothing to choose. The other
            // answers are in `persistence.rs`.
            let response: Value = serde_json::from_str(&text)?;
            assert_eq!(response["error"]["code"], "stale-state", "{response}");
            continue;
        }
        assert_eq!(again(method, &text)?, text, "{name}");
        let response: Value = serde_json::from_str(&text)?;
        assert_eq!(response["protocol"], app_api::NAME);
        assert_eq!(response["version"], app_api::VERSION);
        assert_eq!(response["ok"], true, "{name}: {response}");
        let body = response["data"].as_object().context("reply body")?;
        assert_eq!(body.len(), 1);
        assert!(
            body.contains_key(method.response_key()),
            "{name}: {response}"
        );
        if method == Method::Execute {
            operation_id = body[method.response_key()]["id"]
                .as_str()
                .context("accepted operation")?
                .into();
        }
    }
    drop(proxy);
    session.shutdown().await
}
