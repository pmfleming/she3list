//! The contract as it was published before the messages had types, for callers that are not
//! Rust. It is what it was, field by field: the schema of the parameters is guessed from
//! their example, and says less than the types in [`crate::params`].
//!
//! Known to be wrong, and left:
//!
//! * `wait_for_services` of `pair` does nothing.
//! * `errors` has 14 of the 24 codes the daemon sends, and `daemon-unavailable`, which it
//!   does not send.
use serde_json::{Map, Value, json};

use crate::{
    NAME, STREAMS, VERSION, events,
    methods::Method,
    params::{AdapterOperation, AudioRoute, DeviceOperation, LaunchState},
    replies::ErrorCode,
    stream,
};

/// How many of [`ErrorCode::ALL`] the contract has.
const PUBLISHED_ERRORS: usize = 14;

/// The entry of a method, without its name.
pub(crate) fn published(method: Method, description: &str) -> Value {
    let mut example = method.example();
    // The list of required fields has the order of the example.
    example.sort_all_objects();
    json!({
        "description": description,
        "params_schema": schema(method, &example),
        "params_example": example,
        "response_key": method.response_key(),
        "stream": method.stream(),
        "cancellable": matches!(
            method,
            Method::Scan | Method::OperateDevice | Method::SendFile
        ),
        "required_capability": match method {
            Method::SendFile => Some("can_send_file"),
            Method::SetAudioProfile | Method::SetAudioDefault => Some("audio_device"),
            _ => None,
        },
    })
}

fn schema(method: Method, example: &Value) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (name, value) in example.as_object().into_iter().flatten() {
        let mut schema = guessed(value);
        constrain(method, name, &mut schema);
        properties.insert(name.clone(), schema);
        if required_fields(method).contains(&name.as_str()) {
            required.push(name);
        }
    }
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": method != Method::UpdateAdapter,
    })
}

fn required_fields(method: Method) -> &'static [&'static str] {
    match method {
        Method::Power => &["powered"],
        Method::OperationStatus => &["request_id"],
        Method::OperateAdapter | Method::OperateDevice => &["key", "operation"],
        Method::UpdateAdapter => &["key", "changes"],
        Method::UpdateDevicePolicy => &["key"],
        Method::SendFile => &["device_key", "path"],
        Method::AnswerFile | Method::AnswerPairing => &["request_id", "accept"],
        Method::SetAudioProfile => &["device_key", "profile_key"],
        Method::SetAudioDefault => &["device_key", "endpoint_key"],
        _ => &[],
    }
}

fn guessed(value: &Value) -> Value {
    match value {
        Value::Null => json!({ "type": ["string", "null"] }),
        Value::Bool(_) => json!({ "type": "boolean" }),
        Value::Number(_) => json!({ "type": "integer", "minimum": 0 }),
        Value::String(_) => json!({ "type": "string", "minLength": 1 }),
        Value::Array(_) => json!({ "type": "array" }),
        Value::Object(_) => json!({ "type": "object" }),
    }
}

fn constrain(method: Method, field: &str, schema: &mut Value) {
    match (method, field) {
        (Method::UpdateAdapter, "changes") => {
            *schema = json!({
                "type": "object", "minProperties": 1, "additionalProperties": false,
                "properties": {
                    "alias": {"type": "string", "minLength": 1},
                    "discoverable_timeout": {"type": "integer", "minimum": 0, "maximum": u32::MAX},
                    "pairable_timeout": {"type": "integer", "minimum": 0, "maximum": u32::MAX}
                }
            });
        }
        (Method::OperateAdapter, "operation") => schema["enum"] = json!(AdapterOperation::NAMES),
        (Method::OperateDevice, "operation") => schema["enum"] = json!(DeviceOperation::NAMES),
        (Method::UpdateManagement, "launch_state") => schema["enum"] = json!(LaunchState::ALL),
        (Method::UpdateDevicePolicy, "audio_route_on_connect") => {
            schema["enum"] = json!(AudioRoute::ALL);
        }
        (Method::UpdateDevicePolicy, "fast_pair_controls_enabled") => {
            schema["type"] = json!(["boolean", "null"]);
        }
        (Method::Scan, "timeout_ms") => {
            schema["minimum"] = json!(1_000);
            schema["maximum"] = json!(60_000);
        }
        _ => {}
    }
}

fn operation_parameters() -> Value {
    json!({
        "adapter": {
            "set-alias": { "required": ["alias"], "properties": { "alias": { "type": "string", "minLength": 1 } } },
            "set-discoverable": { "required": ["discoverable"], "properties": { "discoverable": { "type": "boolean" } } },
            "set-pairable": { "required": ["pairable"], "properties": { "pairable": { "type": "boolean" } } },
            "set-discoverable-timeout": { "required": ["timeout"], "properties": { "timeout": { "type": "integer", "minimum": 0, "maximum": u32::MAX } } },
            "set-pairable-timeout": { "required": ["timeout"], "properties": { "timeout": { "type": "integer", "minimum": 0, "maximum": u32::MAX } } },
        },
        "device": {
            "pair": { "properties": {
                "power_on": { "type": "boolean" },
                "trust_after_pair": { "type": "boolean" },
                "wait_for_services": { "type": "boolean" },
                "fast_pair_anti_spoofing_public_key": { "type": "string" }
            } },
            "connect": { "properties": {
                "power_on": { "type": "boolean" },
                "trust": { "type": "boolean" },
                "wait_for_services": { "type": "boolean" }
            } },
            "disconnect": { "properties": {} },
            "remove": { "properties": {} },
            "set-trusted": { "required": ["trusted"], "properties": { "trusted": { "type": "boolean" } } },
            "set-blocked": { "required": ["blocked"], "properties": { "blocked": { "type": "boolean" } } },
            "set-wake-allowed": { "required": ["wake_allowed"], "properties": { "wake_allowed": { "type": "boolean" } } },
            "set-alias": { "required": ["alias"], "properties": { "alias": { "type": "string", "minLength": 1 } } },
            "reset-alias": { "properties": {} },
            "provision-fast-pair": { "required": [], "properties": { "anti_spoofing_public_key": { "type": "string" } } },
            "set-multipoint": { "required": ["enabled"], "properties": { "enabled": { "type": "boolean" } } },
            "set-noise-control": { "required": ["mode"], "properties": { "mode": { "enum": ["transparent", "adaptive", "off", "noise-cancelling"] } } },
        }
    })
}

/// The methods, streams, operations and errors as JSON, with sorted keys.
pub fn registry() -> Value {
    let parameters = operation_parameters();
    let errors = &ErrorCode::ALL[..PUBLISHED_ERRORS];
    let mut registry = json!({
        "protocol": NAME,
        "version": VERSION,
        "methods": Method::ALL.iter().map(|method| method.registry_entry()).collect::<Vec<_>>(),
        "streams": STREAMS.iter().map(|name| json!({
            "name": name,
            "events": events::names(name),
        })).collect::<Vec<_>>(),
        "operations": {
            "adapter": {
                "names": AdapterOperation::NAMES,
                "parameters": parameters["adapter"],
            },
            "device": {
                "names": DeviceOperation::NAMES,
                "parameters": parameters["device"],
            },
        },
        "errors": errors.iter().map(|code| json!({
            "code": code.as_str(),
            "retryable": code.retryable(),
        })).collect::<Vec<_>>(),
        "compatibility": {
            "request_unknown_fields": "method-dependent",
            "response_unknown_fields": "ignore",
            "event_recovery_method": Method::GetRequests.name(),
            "operation_ordering": {
                "status_method": Method::OperationStatus.name(),
                "identity": "never-reused-request-id",
                "revision": "exact-positive-integer-per-operation",
                "visibility": "caller-owned-receipts-status-snapshot-events",
                "terminal_limit": crate::MAX_ENDED_OPERATIONS,
                "terminal_retention_ms": crate::OPERATION_RETENTION_SECONDS * 1000,
                "missing": "unknown-not-success-no-replay",
                "cancellation": "worker-stopped-not-effect-rollback"
            },
            "snapshot_ordering": {
                "streams": [stream::CHANGED, stream::AUDIO],
                "reads": [
                    Method::GetSnapshot.name(),
                    Method::GetAudio.name(),
                ],
                "watermark": "data.state",
                "semantics": "full-replacement",
                "epoch": "opaque-publisher-lifetime",
                "revision": "exact-positive-integer",
                "coalescing": "revision-skips-allowed",
                "mutation_snapshots": "unwatermarked-observations-not-live-state"
            },
        },
    });
    registry.sort_all_objects();
    registry
}
