use std::sync::Arc;

use anyhow::{Context, Result};
use futures::FutureExt;
use nm_api::events::Data;
use nm_api::methods::{Method, Request};
use nm_api::registry::{STREAMS, Stream};
use nm_api::replies::{Subscribed, Subscription, success};
use serde_json::{Value, json};
use shelllist_daemon_core::CallError;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::daemon_event::{publish, subscription_event};
use crate::daemon_runtime::{DaemonRuntime, next_request_id};
use crate::error::{DomainError, ErrorOperation, ErrorReport, operation_result};
use crate::output::api_error_value_for;
use crate::protocol::MethodExt;

mod calls;
use calls::Calls;

/// Answers one call. This blocks: a call waits for its work in one of the runtime's queues.
pub(crate) fn dispatch_call(
    method: &str,
    params_json: &str,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
    runtime: &Arc<DaemonRuntime>,
) -> Result<Value> {
    let Some(method) = Method::parse(method) else {
        return Err(unsupported_method(method));
    };
    let result = request(method, params_json).and_then(|request| {
        request
            .dispatch(&Calls { runtime, emitter }, owner)
            .now_or_never()
            .context("a call waited as a future")?
    });
    operation_result(method.operation(), result).map(success)
}

fn unsupported_method(method: &str) -> anyhow::Error {
    DomainError::validation(
        ErrorOperation::ParseRequest,
        format!("unsupported D-Bus method key: {method}"),
    )
    .with_detail("method", method)
    .into()
}

fn request(method: Method, params_json: &str) -> Result<Request> {
    Request::decode_text(method.name(), params_json.trim()).map_err(|error| match error {
        CallError::Params(error) => DomainError::validation(ErrorOperation::ParseRequest, &error)
            .with_detail("transport", "dbus")
            .with_cause(error.into())
            .into(),
        CallError::UnknownMethod => unsupported_method(method.name()),
    })
}

pub(crate) fn subscribe_streams(
    streams: Vec<String>,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
    runtime: &Arc<DaemonRuntime>,
) -> Result<Value> {
    let streams = normalized_streams(streams)?;
    let id = next_request_id("sub");
    runtime.subscribe(id.clone(), owner, streams.clone(), emitter.clone())?;
    for event in streams
        .iter()
        .filter_map(|stream| Data::subscribed(*stream))
    {
        publish(&emitter, subscription_event(&id, event));
    }
    Ok(success(Subscribed {
        subscription: Subscription { id, streams },
    }))
}

pub(crate) fn json_response(result: Result<Value>) -> String {
    let value = result.unwrap_or_else(|err| {
        api_error_value_for(&ErrorReport::from_error(&err, ErrorOperation::Unknown))
    });
    value.to_string()
}

fn normalized_streams(streams: Vec<String>) -> Result<Vec<Stream>> {
    if streams.is_empty() {
        return Ok(Stream::defaults());
    }
    let mut normalized = Vec::new();
    let mut unsupported = Vec::new();
    for name in streams {
        match Stream::parse_subscription(&name) {
            Some(stream) if !normalized.contains(&stream) => normalized.push(stream),
            Some(_) => {}
            None => unsupported.push(name),
        }
    }
    if unsupported.is_empty() {
        Ok(normalized)
    } else {
        Err(unsupported_streams_error(unsupported))
    }
}

fn unsupported_streams_error(unsupported: Vec<String>) -> anyhow::Error {
    let supported = STREAMS
        .iter()
        .filter(|spec| spec.subscribable)
        .map(|spec| spec.stream)
        .collect::<Vec<_>>();
    DomainError::validation(
        ErrorOperation::Subscribe,
        "subscription contains unsupported event streams",
    )
    .with_detail("unsupported_streams", json!(unsupported))
    .with_detail("supported_streams", json!(supported))
    .into()
}
