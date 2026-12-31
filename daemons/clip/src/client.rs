use anyhow::{Context, Result};
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;
use shelllist_daemon_core::{DaemonEndpoint, MAX_JSONL_REQUEST_BYTES};
use shelllist_daemon_tokio::{
    CorrelationPolicy, JsonlClientConfig, run_jsonl_client_with_input_limit,
};
use zbus::proxy::SignalStream;

use crate::daemon::{BUS_NAME, INTERFACE, OBJECT_PATH};

const ENDPOINT: DaemonEndpoint =
    DaemonEndpoint::new("clip-daemon", BUS_NAME, OBJECT_PATH, INTERFACE);

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClipCorrelation;

impl CorrelationPolicy for ClipCorrelation {
    fn operation_id<'a>(&self, response: &'a Value) -> Option<&'a str> {
        response.pointer("/data/operation/id")?.as_str()
    }

    fn event_id(&self, stream: &str, event: &Value) -> Option<String> {
        if stream == crate::protocol::stream::OPERATION {
            event.pointer("/data/operation/id")
        } else {
            event.get("subscription_id")
        }
        .and_then(Value::as_str)
        .map(str::to_owned)
    }

    fn is_terminal(&self, stream: &str, event: &Value) -> bool {
        stream == crate::protocol::stream::OPERATION
            && matches!(
                event.get("event").and_then(Value::as_str),
                Some("completed" | "failed" | "cancelled" | "unknown")
            )
    }
}

const OUTCOME_UNKNOWN: &str = "Screenshot outcome unknown; do not replay";

async fn daemon_proxy(connection: &zbus::Connection) -> zbus::Result<zbus::Proxy<'_>> {
    zbus::Proxy::new(connection, BUS_NAME, OBJECT_PATH, INTERFACE).await
}

/// Fail with the daemon's error message unless the response is a success.
fn ensure_ok(response: &Value, fallback: &str) -> Result<()> {
    anyhow::ensure!(
        response["ok"] == true,
        "{}",
        response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or(fallback)
    );
    Ok(())
}

async fn call(proxy: &zbus::Proxy<'_>, method: &str, params: Value) -> Result<Value> {
    let response: String = proxy.call("Call", &(method, params.to_string())).await?;
    Ok(serde_json::from_str(&response)?)
}

async fn next_event(events: &mut SignalStream<'_>, ended: &'static str) -> Result<Value> {
    let message = events.next().await.context(ended)?;
    let (_, event): (String, String) = message.body().deserialize()?;
    Ok(serde_json::from_str(&event)?)
}

pub async fn publish(mime: &str, bytes: Vec<u8>) -> Result<()> {
    let connection = zbus::Connection::session()
        .await
        .context("connect to session D-Bus")?;
    let proxy = daemon_proxy(&connection)
        .await
        .context("create clip-daemon proxy")?;
    let response: String = proxy
        .call("Publish", &(mime, bytes))
        .await
        .context("publish clipboard content")?;
    let response: Value =
        serde_json::from_str(&response).context("decode clipboard publish response")?;
    ensure_ok(&response, "clip-daemon rejected the clipboard content")
}

pub async fn screenshot(screen: bool, annotate: bool) -> Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = daemon_proxy(&connection).await?;
    let mut events = proxy.receive_signal("Event").await?;
    // Ensure the receiver exists before launching. Keep this connection alive
    // throughout the interactive effect; CLI success now means a terminal result,
    // not merely acceptance followed by owner-loss cancellation.
    let subscription = subscribe_operations(&proxy, &mut events).await?;
    let mode = if screen { "screen" } else { "region" };
    let params = serde_json::json!({ "mode": mode, "annotate": annotate });
    let response = call(&proxy, "clipboard.capture.interactive", params).await?;
    ensure_ok(&response, "Screenshot request failed")?;
    let started = &response["data"]["operation"];
    let id = started["id"]
        .as_str()
        .context("Missing screenshot operation identity")?;
    let operation = await_outcome(&proxy, &mut events, &subscription, id, started.clone()).await?;
    anyhow::ensure!(
        operation["status"] == "completed",
        "Screenshot did not complete: {}",
        operation["status"].as_str().unwrap_or("unknown")
    );
    Ok(())
}

/// Subscribe to operation events; returns once the subscription is acknowledged.
async fn subscribe_operations(
    proxy: &zbus::Proxy<'_>,
    events: &mut SignalStream<'_>,
) -> Result<String> {
    let subscribed: String = proxy
        .call("Subscribe", &(vec![crate::protocol::stream::OPERATION],))
        .await?;
    let subscribed: Value = serde_json::from_str(&subscribed)?;
    anyhow::ensure!(
        subscribed["ok"] == true,
        "Could not observe screenshot completion"
    );
    let subscription = subscribed["data"]["subscription"]["id"]
        .as_str()
        .context("Missing subscription identity")?;
    loop {
        let event = next_event(events, "Screenshot observation ended").await?;
        if event["subscription_id"] == subscription && event["event"] == "subscribed" {
            return Ok(subscription.to_owned());
        }
    }
}

/// Follow a started operation to its outcome through events, polling its
/// status each second in case an event is lost.
async fn await_outcome(
    proxy: &zbus::Proxy<'_>,
    events: &mut SignalStream<'_>,
    subscription: &str,
    id: &str,
    mut operation: Value,
) -> Result<Value> {
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while operation["status"] == "started" {
        tokio::select! {
            event = next_event(events, OUTCOME_UNKNOWN) => {
                let event = event?;
                if event["subscription_id"] == subscription && event["data"]["operation"]["id"] == id {
                    operation = event["data"]["operation"].clone();
                }
            }
            _ = timer.tick() => {
                let params = serde_json::json!({"operation_id":id});
                let status = tokio::time::timeout(Duration::from_secs(3),
                    call(proxy, "clipboard.operation.status", params)).await
                    .context(OUTCOME_UNKNOWN)??;
                anyhow::ensure!(status["ok"] == true && status["data"]["operation"]["id"] == id,
                    OUTCOME_UNKNOWN);
                operation = status["data"]["operation"].clone();
            }
        }
    }
    Ok(operation)
}

pub async fn run() -> Result<()> {
    // Text publication supports large selections, and JSON escaping can expand
    // the default 16 MiB selection sixfold. Do not apply the small RPC default.
    run_jsonl_client_with_input_limit(
        JsonlClientConfig {
            endpoint: ENDPOINT,
            correlation: ClipCorrelation,
            pending_event_limit: 32,
            max_in_flight_requests: 64,
            shutdown_timeout: None,
        },
        MAX_JSONL_REQUEST_BYTES,
    )
    .await
}
