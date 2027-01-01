//! An event that all subscribers share is written once. A caller cannot tell it from one that
//! was made for it, and it follows the same rules.
use crate::transport_tests::route;
use anyhow::Result;
use serde_json::{Value, json, value::RawValue};
use shelllist_daemon_core::{
    ApiIdentity, Correlation, ReceivedEvent, RouteKind, ServerMessage, wire::SharedEvent,
};
use std::sync::Arc;
use std::time::Duration;

use super::{BasicCorrelation, EventCorrelation, OutputCommand, OutputState, emit_command};

const API: ApiIdentity = ApiIdentity::new("bar-api", 1);

fn lines(bytes: &[u8]) -> Vec<Value> {
    let lines = std::str::from_utf8(bytes).unwrap().lines();
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn encoded(value: &Value) -> Arc<RawValue> {
    RawValue::from_string(value.to_string()).unwrap().into()
}

/// One bar-style event, either as a value tree or as a shared envelope.
fn event(shared: bool, kind: &str, subscription: &str, data: &Value) -> OutputCommand {
    if shared {
        let event = SharedEvent::new(
            API,
            "battery.changed",
            kind,
            Correlation::Subscription(subscription),
            encoded(data),
        );
        OutputCommand::SharedEvent {
            correlation: EventCorrelation::subscription(&event),
            event,
        }
    } else {
        OutputCommand::Event {
            stream: "battery.changed".into(),
            event: json!({"protocol":"bar-api","version":1,"stream":"battery.changed",
                "event":kind,"subscription_id":subscription,"data":data}),
        }
    }
}

fn acknowledgement(id: &str, route: Option<shelllist_daemon_core::ClientRoute>) -> OutputCommand {
    OutputCommand::Response {
        id: format!("view::{id}"),
        result: Ok(
            json!({"protocol":"bar-api","version":1,"ok":true,"data":{"subscription":{"id":id}}}),
        ),
        cancelled_request_id: None,
        route,
    }
}

#[tokio::test]
async fn an_early_event_waits_for_its_reply_and_goes_where_the_reply_went() -> Result<()> {
    let owner = route("view", 3, RouteKind::Subscription);
    let mut written = Vec::new();
    for shared in [false, true] {
        let mut state = OutputState::new(BasicCorrelation, 8);
        let mut bytes = Vec::new();
        let first =
            json!({"percentage": 42, "label": "é \"q\"\n", "nested": {"a": [1.5, null, true]}});
        let second = json!({"percentage": 43});
        for command in [
            event(shared, "subscribed", "s-1", &first),
            acknowledgement("s-1", Some(owner.clone())),
            event(shared, "changed", "s-1", &second),
        ] {
            emit_command(&mut bytes, &mut state, command).await?;
        }
        let text = std::str::from_utf8(&bytes)?;
        let mut messages = text.lines().map(ServerMessage::parse);
        let Some(Ok(ServerMessage::Response { route, result, .. })) = messages.next() else {
            panic!("the reply comes first: {text}");
        };
        assert_eq!((route.as_ref(), result.is_ok()), (Some(&owner), true));
        for (kind, data) in [("subscribed", &first), ("changed", &second)] {
            let Some(Ok(ServerMessage::Event {
                stream,
                route,
                event,
            })) = messages.next()
            else {
                panic!("then the events: {text}");
            };
            assert_eq!(
                (stream.as_str(), route.as_ref()),
                ("battery.changed", Some(&owner))
            );
            let event = ReceivedEvent::parse(API, event.get()).unwrap();
            assert_eq!(
                (event.stream.as_str(), event.event.as_str()),
                ("battery.changed", kind)
            );
            assert_eq!(event.subscription_id.as_deref(), Some("s-1"));
            assert_eq!(&serde_json::from_str::<Value>(event.data.get())?, data);
        }
        assert!(messages.next().is_none());
        written.push(lines(&bytes));
    }
    assert_eq!(written[0], written[1]);
    Ok(())
}

/// Each is told apart by its kind, and one that answers a request goes back to who asked.
#[tokio::test]
async fn what_is_no_event_says_what_it_is() -> Result<()> {
    let call = route("view", 3, RouteKind::Call);
    let mut state = OutputState::new(BasicCorrelation, 8);
    let mut bytes = Vec::new();
    let reply = r#"{"protocol":"bar-api","version":1,"ok":true,"data":{"z":1,"a":2}}"#;
    for command in [
        OutputCommand::EncodedResponse {
            id: "call".into(),
            response: RawValue::from_string(reply.into())?,
            route: Some(call.clone()),
        },
        OutputCommand::RequestError {
            id: "lost".into(),
            outcome: "outcome-unknown",
            message: "no reply".into(),
            route: Some(call.clone()),
        },
        OutputCommand::ProtocolError("missing field `op`".into()),
        OutputCommand::TransportError("gone".into()),
        OutputCommand::Shutdown("bye".into()),
    ] {
        emit_command(&mut bytes, &mut state, command).await?;
    }
    let text = std::str::from_utf8(&bytes)?;
    let messages: Result<Vec<_>, _> = text.lines().map(ServerMessage::parse).collect();
    let messages = messages.unwrap();
    let [
        ServerMessage::Response {
            id,
            route,
            result: Ok(given),
        },
        ServerMessage::Response {
            id: lost,
            route: asked,
            result: Err(refusal),
        },
        ServerMessage::ProtocolError(wrong),
        ServerMessage::TransportError(gone),
        ServerMessage::Response {
            id: bye,
            route: None,
            result: Ok(_),
        },
    ] = messages.as_slice()
    else {
        panic!("{messages:?}");
    };
    assert_eq!((id.as_str(), given.get()), ("call", reply));
    assert_eq!((route.as_ref(), asked.as_ref()), (Some(&call), Some(&call)));
    assert_eq!(
        (lost.as_str(), refusal.error.as_str()),
        ("lost", "no reply")
    );
    assert_eq!(refusal.outcome.as_deref(), Some("outcome-unknown"));
    assert_eq!(
        (wrong.as_str(), gone.as_str()),
        ("missing field `op`", "gone")
    );
    assert_eq!(bye, "bye");
    Ok(())
}

#[tokio::test]
async fn shared_untracked_events_carry_no_route() -> Result<()> {
    let mut state = OutputState::new(BasicCorrelation, 2);
    let mut bytes = Vec::new();
    let data = json!({"b":2,"a":1});
    let event = SharedEvent::new(
        API,
        "x.changed",
        "changed",
        Correlation::None,
        encoded(&data),
    );
    let value = shelllist_daemon_core::wire::Event::new(
        API,
        "x.changed",
        "changed",
        Correlation::None,
        data,
    )
    .into_value()?;
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::SharedEvent {
            correlation: EventCorrelation::subscription(&event),
            event,
        },
    )
    .await?;
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::Event {
            stream: "x.changed".into(),
            event: value,
        },
    )
    .await?;
    let lines = lines(&bytes);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], lines[1]);
    assert!(lines[0].get("route").is_none());
    Ok(())
}

// Suppression, terminal cleanup and buffering act on the correlation the
// producer states, exactly as on the policy's reading of a value event.
#[tokio::test]
async fn shared_events_follow_cancellation_and_terminal_cleanup() -> Result<()> {
    let mut state = OutputState::new(BasicCorrelation, 4);
    let mut bytes = Vec::new();
    let data = json!({"n":1});
    emit_command(&mut bytes, &mut state, acknowledgement("live", None)).await?;
    emit_command(&mut bytes, &mut state, acknowledgement("op", None)).await?;
    emit_command(
        &mut bytes,
        &mut state,
        event(true, "changed", "live", &data),
    )
    .await?;
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::Cancelled("live".into()),
    )
    .await?;
    emit_command(
        &mut bytes,
        &mut state,
        event(true, "changed", "live", &data),
    )
    .await?;
    // A terminal operation event is delivered, then ends its ID.
    let last = SharedEvent::new(
        API,
        "op.progress",
        "done",
        Correlation::Request("op"),
        encoded(&data),
    );
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::SharedEvent {
            event: last.clone(),
            correlation: EventCorrelation {
                id: Some("op".into()),
                terminal: true,
            },
        },
    )
    .await?;
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::SharedEvent {
            event: last,
            correlation: EventCorrelation {
                id: Some("op".into()),
                terminal: false,
            },
        },
    )
    .await?;
    let lines = lines(&bytes);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[2]["event"]["subscription_id"], "live");
    assert_eq!(lines[3]["event"]["request_id"], "op");
    assert!(state.active_ids().is_empty());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn early_shared_events_age_out_and_abandoned_work_mutes_them() -> Result<()> {
    let age = Duration::from_secs(10);
    let mut state = OutputState::new(BasicCorrelation, 2).with_max_age(age);
    let mut bytes = Vec::new();
    let data = json!({"n":1});
    emit_command(
        &mut bytes,
        &mut state,
        event(true, "changed", "orphan", &data),
    )
    .await?;
    emit_command(
        &mut bytes,
        &mut state,
        event(true, "changed", "late", &data),
    )
    .await?;
    // Full and still young: the bound retires the transport, with a notice.
    let mut full = Vec::new();
    let mut young = OutputState::new(BasicCorrelation, 1).with_max_age(age);
    emit_command(&mut full, &mut young, event(true, "changed", "a", &data)).await?;
    assert!(
        emit_command(&mut full, &mut young, event(true, "changed", "b", &data))
            .await
            .is_err()
    );
    let full = self::lines(&full);
    assert_eq!(full[0]["kind"], "transport-error");
    // The reply of abandoned work names "late": its early event is dropped.
    emit_command(
        &mut bytes,
        &mut state,
        OutputCommand::Abandoned(crate::JsonPayload::Value(
            json!({"data":{"subscription":{"id":"late"}}}),
        )),
    )
    .await?;
    tokio::time::advance(age).await;
    emit_command(
        &mut bytes,
        &mut state,
        event(true, "changed", "fresh", &data),
    )
    .await?;
    emit_command(&mut bytes, &mut state, acknowledgement("orphan", None)).await?;
    emit_command(&mut bytes, &mut state, acknowledgement("late", None)).await?;
    emit_command(&mut bytes, &mut state, acknowledgement("fresh", None)).await?;
    let lines = lines(&bytes);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[3]["event"]["subscription_id"], "fresh");
    assert_eq!(state.active_ids(), ["fresh"]);
    Ok(())
}
