use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::fmt;

#[path = "jsonl_request.rs"]
mod request;

/// Default UTF-8 bytes in one bridge input record, excluding LF or CRLF.
/// Enforced before JSON parsing; this does not bound direct D-Bus calls/results.
pub const DEFAULT_JSONL_REQUEST_BYTES: usize = 1024 * 1024;
/// Hard ceiling for explicitly configured bulk clients (notably clipboard text).
/// Matches the D-Bus message ceiling; actual D-Bus payloads must also fit headers.
pub const MAX_JSONL_REQUEST_BYTES: usize = 128 * 1024 * 1024;

/// One client record. `Call` keeps its parameters as the JSON text the client
/// sent: the socket hands them to the daemon without building a value tree.
pub enum ClientRequest {
    Call {
        id: String,
        method: String,
        /// `null` when the record has no `params`.
        params: Box<RawValue>,
    },
    Subscribe {
        id: String,
        streams: Vec<String>,
    },
    Cancel {
        id: String,
        request_id: String,
    },
    /// Release subscriptions belonging to the routed consumer. In-flight
    /// replies retain their route so a detached frontend can cancel late IDs.
    Release {
        id: String,
    },
    Shutdown {
        id: String,
    },
}

/// Without the parameters: a password can be among them.
impl fmt::Debug for ClientRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, id, field): (_, _, Option<(_, &dyn fmt::Debug)>) = match self {
            Self::Call { id, method, .. } => ("Call", id, Some(("method", method))),
            Self::Subscribe { id, streams } => ("Subscribe", id, Some(("streams", streams))),
            Self::Cancel { id, request_id } => ("Cancel", id, Some(("request_id", request_id))),
            Self::Release { id } => ("Release", id, None),
            Self::Shutdown { id } => ("Shutdown", id, None),
        };
        let mut text = formatter.debug_struct(name);
        text.field("id", id);
        if let Some((name, value)) = field {
            text.field(name, value);
        }
        match self {
            Self::Call { .. } => text.finish_non_exhaustive(),
            _ => text.finish(),
        }
    }
}

impl PartialEq for ClientRequest {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Call { id, method, params },
                Self::Call {
                    id: other_id,
                    method: other_method,
                    params: other_params,
                },
            ) => id == other_id && method == other_method && params.get() == other_params.get(),
            (
                Self::Subscribe { id, streams },
                Self::Subscribe {
                    id: other_id,
                    streams: other_streams,
                },
            ) => id == other_id && streams == other_streams,
            (
                Self::Cancel { id, request_id },
                Self::Cancel {
                    id: other_id,
                    request_id: other_request,
                },
            ) => id == other_id && request_id == other_request,
            (Self::Release { id }, Self::Release { id: other })
            | (Self::Shutdown { id }, Self::Shutdown { id: other }) => id == other,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum RouteKind {
    Call,
    Subscription,
    BaseSubscription,
    Control,
}

/// Bridge-local addressing, never forwarded into the domain D-Bus API.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientRoute {
    pub consumer_id: String,
    pub local_id: String,
    pub generation: u64,
    pub kind: RouteKind,
}

/// Unrouted legacy clients keep their existing wire format. Deserialization
/// is implemented in `jsonl_request`: `params` stays JSON text.
#[derive(Debug, PartialEq)]
pub struct ClientMessage {
    pub request: ClientRequest,
    pub route: Option<ClientRoute>,
}

impl ClientMessage {
    pub fn validate(&self) -> Result<(), &'static str> {
        let Some(route) = &self.route else {
            return if matches!(self.request, ClientRequest::Release { .. }) {
                Err("release requires a consumer route")
            } else {
                Ok(())
            };
        };
        if !(1..=256).contains(&route.consumer_id.len())
            || !(1..=1024).contains(&route.local_id.len())
        {
            return Err("invalid bridge route identifier length");
        }
        let valid = matches!(
            (&self.request, route.kind),
            (ClientRequest::Call { .. }, RouteKind::Call)
                | (
                    ClientRequest::Subscribe { .. },
                    RouteKind::Subscription | RouteKind::BaseSubscription
                )
                | (
                    ClientRequest::Cancel { .. } | ClientRequest::Release { .. },
                    RouteKind::Control
                )
        );
        if valid {
            Ok(())
        } else {
            Err("bridge route kind does not match request")
        }
    }
}

#[must_use]
pub fn addressed_message(mut message: Value, route: Option<&ClientRoute>) -> Value {
    if let Some(route) = route {
        message["route"] = json!(route);
    }
    message
}

#[must_use]
pub fn response_message(id: &str, response: Value) -> Value {
    let mut message = json!({ "kind": "response", "id": id, "ok": true });
    message["response"] = response;
    message
}

#[must_use]
pub fn response_error_message(id: &str, error: impl Into<String>) -> Value {
    json!({ "kind": "response", "id": id, "ok": false, "error": error.into() })
}

#[must_use]
pub fn event_message(stream: &str, event: Value) -> Value {
    let mut message = json!({ "kind": "event", "stream": stream });
    message["event"] = event;
    message
}

#[must_use]
pub fn protocol_error_message(error: impl Into<String>) -> Value {
    json!({ "kind": "protocol-error", "error": error.into() })
}

#[must_use]
pub fn transport_error_message(error: impl Into<String>) -> Value {
    json!({ "kind": "transport-error", "outcome": "transport-generation-failure", "error": error.into() })
}

#[must_use]
pub fn shutdown_message(id: &str) -> Value {
    response_message(id, json!({ "shutdown": true }))
}

#[cfg(test)]
mod tests {
    use super::{ClientMessage, ClientRequest, ClientRoute, RouteKind};
    use serde_json::{Value, json, value::RawValue};

    #[test]
    fn validates_route_kinds_and_identifier_bounds() -> serde_json::Result<()> {
        for (op, kind, consumer, valid) in [
            ("call", "call", "view".into(), true),
            ("subscribe", "subscription", "view".into(), true),
            ("release", "control", "view".into(), true),
            ("call", "control", "view".into(), false),
            ("subscribe", "call", "view".into(), false),
            ("release", "call", "view".into(), false),
            ("call", "call", "".into(), false),
            ("call", "call", "v".repeat(257), false),
        ] {
            let message: ClientMessage = serde_json::from_value(json!({
                "op": op, "id": "1", "method": "things.get",
                "route": { "consumerId": consumer, "localId": "1", "generation": 0, "kind": kind }
            }))?;
            assert_eq!(message.validate().is_ok(), valid, "{op}/{kind}");
        }
        let release: ClientMessage = serde_json::from_value(json!({ "op": "release", "id": "1" }))?;
        assert!(release.validate().is_err());
        Ok(())
    }

    fn read(text: &str) -> Result<ClientMessage, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    #[test]
    fn a_request_is_read_by_its_operation() -> Result<(), String> {
        let call = |params: &str| ClientRequest::Call {
            id: "1".into(),
            method: "m".into(),
            params: RawValue::from_string(params.into()).unwrap(),
        };
        let subscribe = |streams: &[&str]| ClientRequest::Subscribe {
            id: "1".into(),
            streams: streams.iter().map(|it| (*it).into()).collect(),
        };
        let cancel = ClientRequest::Cancel {
            id: "1".into(),
            request_id: "r".into(),
        };
        let (release, shutdown) = (
            ClientRequest::Release { id: "1".into() },
            ClientRequest::Shutdown { id: "1".into() },
        );
        for (line, expected) in [
            (r#"{"op":"call","id":"1","method":"m"}"#, call("null")),
            // The parameters stay as they came, also where they are no number of Rust.
            (
                r#"{"params":{"b": 1e400, "a":[]},"method":"m","id":"1","op":"call"}"#,
                call(r#"{"b": 1e400, "a":[]}"#),
            ),
            (r#"{"op":"subscribe","id":"1"}"#, subscribe(&[])),
            (
                r#"{"op":"subscribe","id":"1","streams":["a","b"]}"#,
                subscribe(&["a", "b"]),
            ),
            (r#"{"op":"cancel","id":"1","request_id":"r"}"#, cancel),
            (r#"{"op":"release","id":"1"}"#, release),
            // What belongs to another operation or to none is passed over.
            (
                r#"{"op":"shutdown","id":"1","streams":5,"new":{}}"#,
                shutdown,
            ),
        ] {
            let message = read(line)?;
            assert_eq!(message.request, expected, "{line}");
            assert_eq!(message.route, None);
            let value: Value = serde_json::from_str(line).unwrap_or_default();
            if value.is_object() {
                let message: ClientMessage = serde_json::from_value(value).unwrap();
                assert_eq!(format!("{:?}", message.request), format!("{expected:?}"));
            }
        }
        let routed = r#"{"op":"release","id":"1","route":{"consumerId":"c","localId":"l","generation":1,"kind":"control"}}"#;
        let route = ClientRoute {
            consumer_id: "c".into(),
            local_id: "l".into(),
            generation: 1,
            kind: RouteKind::Control,
        };
        assert_eq!(read(routed)?.route, Some(route));
        assert_eq!(
            read(r#"{"op":"release","id":"1","route":null}"#)?.route,
            None
        );
        Ok(())
    }

    #[test]
    fn a_refusal_says_which_field_is_wrong() {
        let ops =
            "the field `op` is not one of `call`, `subscribe`, `cancel`, `release`, `shutdown`";
        for (line, expected) in [
            (r#"{"id":"1","method":"m"}"#, "missing field `op`"),
            (r#"{"op":"call","method":"m"}"#, "missing field `id`"),
            (r#"{"op":"call","id":"1"}"#, "missing field `method`"),
            (r#"{"op":"cancel","id":"1"}"#, "missing field `request_id`"),
            (r#"{"op":"bogus","id":5}"#, ops),
            (r#"{"op":null,"id":"1"}"#, ops),
            (
                r#"{"op":"call","id":5,"method":"m"}"#,
                "the field `id` is not a text",
            ),
            (
                r#"{"op":"subscribe","id":"1","streams":null}"#,
                "the field `streams` is not a list of names",
            ),
            (
                r#"{"op":"call","id":"1","method":"m","route":5}"#,
                "the field `route` is not a route",
            ),
            (
                r#"{"op":"call","id":"1","id":"2","method":"m"}"#,
                "duplicate field `id`",
            ),
            (r#"["call","1","m"]"#, "the line is not a JSON record"),
            ("no JSON", "the line is not a JSON record"),
        ] {
            let refusal = read(line).unwrap_err();
            assert!(refusal.starts_with(expected), "{line}: {refusal}");
        }
    }

    /// The caller reads the refusal, and a log may have it. What was sent can be a password.
    #[test]
    fn a_refusal_never_repeats_what_was_sent() {
        let call = json!({"op": "call", "id": "1", "method": "wifi.connect",
            "params": {"password": "made-up-password"}})
        .to_string();
        let text = json!("made-up-password");
        let number = json!(90_210_733);
        let mut lines = vec![
            json!(call).to_string(),
            json!([call]).to_string(),
            text.to_string(),
            number.to_string(),
            call[..call.len() - 3].to_owned(),
            format!("{call} made-up-password"),
            json!({"op": text, "id": "1"}).to_string(),
            r#"{"op":"call","op":"made-up-password","id":"1","method":"m"}"#.into(),
        ];
        for (op, field, wrong) in [
            ("call", "op", &number),
            ("call", "id", &number),
            ("call", "id", &json!([text])),
            ("call", "method", &number),
            ("subscribe", "streams", &text),
            ("subscribe", "streams", &json!(["a", number])),
            ("cancel", "request_id", &number),
            ("call", "route", &text),
            ("call", "route", &json!({"kind": text})),
            ("call", "route", &json!({"consumerId": number})),
            ("call", "route", &json!({"made-up-password": 1})),
        ] {
            let mut line = json!({"op": op, "id": "1", "method": "m", "request_id": "r"});
            line[field] = wrong.clone();
            lines.push(line.to_string());
        }
        for line in lines {
            let refusal = read(&line).unwrap_err();
            let quoted = refusal.contains("made-up-password") || refusal.contains("90210733");
            assert!(!quoted, "{refusal}");
        }
    }

    #[test]
    fn a_message_does_not_print_its_parameters() {
        let text =
            r#"{"op":"call","id":"1","method":"m","params":{"password":"made-up-password"}}"#;
        let message = read(text).unwrap();
        for printed in [format!("{message:?}"), format!("{:?}", message.request)] {
            assert!(printed.contains(r#"method: "m""#), "{printed}");
            assert!(!printed.contains("password"), "{printed}");
        }
    }
}
