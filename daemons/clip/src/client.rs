use anyhow::{Context, Result};
use std::time::Duration;

use clip_api::{
    API, BUS_NAME, Call, ENDPOINT, INTERFACE, OBJECT_PATH, WireError,
    events::{Data, Event},
    methods::{Interactive, OperationStatus, PublishText},
    model::{OperationResult, status},
    params::{InteractiveScreenshot, OperationStatusParams, ScreenshotMode},
    read_body, read_result,
    replies::Subscribed,
    stream,
};
use futures_util::StreamExt;
use serde_json::Value;
use shelllist_daemon_core::MAX_JSONL_REQUEST_BYTES;
use shelllist_daemon_tokio::{
    CorrelationPolicy, JsonlClientConfig, run_jsonl_client_with_input_limit,
};
use zbus::proxy::SignalStream;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClipCorrelation;

impl CorrelationPolicy for ClipCorrelation {
    fn operation_id<'a>(&self, response: &'a Value) -> Option<&'a str> {
        response.pointer("/data/operation/id")?.as_str()
    }

    fn event_id(&self, name: &str, event: &Value) -> Option<String> {
        if name == stream::OPERATION {
            event.pointer("/data/operation/id")
        } else {
            event.get("subscription_id")
        }
        .and_then(Value::as_str)
        .map(str::to_owned)
    }

    fn is_terminal(&self, name: &str, event: &Value) -> bool {
        name == stream::OPERATION
            && matches!(
                event.get("event").and_then(Value::as_str),
                Some(status::COMPLETED | status::FAILED | status::CANCELLED | status::UNKNOWN)
            )
    }
}

const OUTCOME_UNKNOWN: &str = "Screenshot outcome unknown; do not replay";

async fn daemon_proxy(connection: &zbus::Connection) -> zbus::Result<zbus::Proxy<'_>> {
    zbus::Proxy::new(connection, BUS_NAME, OBJECT_PATH, INTERFACE).await
}

/// Fail with the daemon's own words if it refused, and with `fallback` if it said
/// something else.
fn accepted<T>(reply: Result<T, WireError>, fallback: &str) -> Result<T> {
    reply.map_err(|error| match error {
        WireError::Refused(error) => anyhow::anyhow!(error.message),
        _ => anyhow::anyhow!(fallback.to_owned()),
    })
}

async fn call<C: Call>(
    proxy: &zbus::Proxy<'_>,
    params: &C::Params,
) -> Result<Result<C::Result, WireError>>
where
    C::Params: serde::Serialize,
    C::Result: serde::de::DeserializeOwned,
{
    let params = serde_json::to_string(params)?;
    let response: String = proxy.call("Call", &(C::NAME, params)).await?;
    Ok(read_result::<C>(API, &response))
}

/// `None` is an event that this version does not know.
async fn next_event(
    events: &mut SignalStream<'_>,
    ended: &'static str,
) -> Result<Option<Event<'static>>> {
    let message = events.next().await.context(ended)?;
    let (_, event): (String, String) = message.body().deserialize()?;
    Ok(Event::parse(&event)?)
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
    // It answers like the method for text.
    accepted(
        read_result::<PublishText>(API, &response),
        "clip-daemon rejected the clipboard content",
    )?;
    Ok(())
}

pub async fn screenshot(screen: bool, annotate: bool) -> Result<()> {
    let connection = zbus::Connection::session().await?;
    let proxy = daemon_proxy(&connection).await?;
    let mut events = proxy.receive_signal("Event").await?;
    // Ensure the receiver exists before launching. Keep this connection alive
    // throughout the interactive effect; CLI success now means a terminal result,
    // not merely acceptance followed by owner-loss cancellation.
    let subscription = subscribe_operations(&proxy, &mut events).await?;
    let mode = if screen {
        ScreenshotMode::Screen
    } else {
        ScreenshotMode::Region
    };
    let started = accepted(
        call::<Interactive>(&proxy, &InteractiveScreenshot { mode, annotate }).await?,
        "Screenshot request failed",
    )?;
    let operation = await_outcome(&proxy, &mut events, &subscription, started.result).await?;
    anyhow::ensure!(
        operation.status == status::COMPLETED,
        "Screenshot did not complete: {}",
        operation.status
    );
    Ok(())
}

/// Subscribe to operation events; returns once the subscription is acknowledged.
async fn subscribe_operations(
    proxy: &zbus::Proxy<'_>,
    events: &mut SignalStream<'_>,
) -> Result<String> {
    let subscribed: String = proxy.call("Subscribe", &(vec![stream::OPERATION],)).await?;
    let subscription = read_body::<Subscribed>(API, &subscribed)
        .ok()
        .context("Could not observe screenshot completion")?
        .subscription
        .id;
    loop {
        let event = next_event(events, "Screenshot observation ended").await?;
        if event.is_some_and(|event| {
            event.subscription_id == subscription && event.data == Data::Subscribed
        }) {
            return Ok(subscription);
        }
    }
}

/// Follow a started operation to its outcome through events, polling its
/// status each second in case an event is lost.
async fn await_outcome(
    proxy: &zbus::Proxy<'_>,
    events: &mut SignalStream<'_>,
    subscription: &str,
    mut operation: OperationResult,
) -> Result<OperationResult> {
    let params = OperationStatusParams {
        operation_id: operation.id.clone(),
    };
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while operation.status == status::STARTED {
        tokio::select! {
            event = next_event(events, OUTCOME_UNKNOWN) => {
                if let Some(Event { subscription_id, data: Data::Operation(data), .. }) = event?
                    && subscription_id == subscription
                    && data.operation.result.id == params.operation_id
                {
                    operation = data.operation.result;
                }
            }
            _ = timer.tick() => {
                let current = tokio::time::timeout(
                    Duration::from_secs(3),
                    call::<OperationStatus>(proxy, &params),
                )
                .await
                .context(OUTCOME_UNKNOWN)??;
                let current = current.ok().context(OUTCOME_UNKNOWN)?.result;
                anyhow::ensure!(current.id == params.operation_id, OUTCOME_UNKNOWN);
                operation = current;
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
