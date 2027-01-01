//! The calling side of a daemon's socket: writing one line, reading one line.
//!
//! Nothing here reads or writes the socket. A caller brings its own runtime, sends
//! what [`ClientMessage`] serialises to with a line feed after it, and hands each
//! line that arrives to [`ServerMessage::parse`].
//!
//! A newer daemon may add fields, kinds of line and events, so what is not known is
//! ignored or passed on, never an error.
use std::{collections::HashMap, fmt};

use serde::{Deserialize, Serialize, Serializer, de::DeserializeOwned, ser::SerializeMap};
use serde_json::value::{RawValue, to_raw_value};

use crate::{ApiError, ApiIdentity, Call, ClientMessage, ClientRequest, ClientRoute};

impl ClientMessage {
    /// A call of the method `C`, whose parameters the compiler checks.
    pub fn call<C: Call>(
        id: impl Into<String>,
        params: &C::Params,
        route: Option<ClientRoute>,
    ) -> serde_json::Result<Self>
    where
        C::Params: Serialize,
    {
        Ok(Self {
            request: ClientRequest::Call {
                id: id.into(),
                method: C::NAME.into(),
                params: to_raw_value(params)?,
            },
            route,
        })
    }
}

impl Serialize for ClientMessage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match &self.request {
            ClientRequest::Call { id, method, params } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("method", method)?;
                map.serialize_entry("op", "call")?;
                map.serialize_entry("params", params)?;
            }
            ClientRequest::Subscribe { id, .. } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("op", "subscribe")?;
            }
            ClientRequest::Cancel { id, request_id } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("op", "cancel")?;
                map.serialize_entry("request_id", request_id)?;
            }
            ClientRequest::Release { id } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("op", "release")?;
            }
            ClientRequest::Shutdown { id } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("op", "shutdown")?;
            }
        }
        if let Some(route) = &self.route {
            map.serialize_entry("route", route)?;
        }
        if let ClientRequest::Subscribe { streams, .. } = &self.request {
            map.serialize_entry("streams", streams)?;
        }
        map.end()
    }
}

/// One line from a daemon.
#[derive(Debug)]
pub enum ServerMessage {
    /// The answer to the request `id`. The daemon's own envelope is still text, for
    /// [`read_result`] or [`read_body`].
    Response {
        id: String,
        route: Option<ClientRoute>,
        result: Result<Box<RawValue>, TransportRefusal>,
    },
    /// An event, still text, for [`ReceivedEvent::parse`].
    Event {
        stream: String,
        route: Option<ClientRoute>,
        event: Box<RawValue>,
    },
    /// The daemon could not read a line it was sent.
    ProtocolError(String),
    /// The connection is of no more use: connect again and read the state anew.
    TransportError(String),
    /// A kind of line that this version does not know.
    Other(String),
}

/// The socket answered instead of the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportRefusal {
    pub error: String,
    /// `outcome-unknown` when the request may have been carried out. Such a request
    /// is never sent again by itself.
    pub outcome: Option<String>,
}

impl ServerMessage {
    pub fn parse(line: &str) -> Result<Self, WireError> {
        #[derive(Deserialize)]
        struct Line {
            kind: String,
            id: Option<String>,
            response: Option<Box<RawValue>>,
            error: Option<String>,
            outcome: Option<String>,
            stream: Option<String>,
            event: Option<Box<RawValue>>,
            route: Option<ClientRoute>,
        }
        let line: Line = serde_json::from_str(line)?;
        let text = |value: Option<String>| value.unwrap_or_default();
        Ok(match line.kind.as_str() {
            "response" => Self::Response {
                id: line.id.ok_or(WireError::Missing("id"))?,
                route: line.route,
                result: line.response.ok_or(TransportRefusal {
                    error: text(line.error),
                    outcome: line.outcome,
                }),
            },
            "event" => Self::Event {
                stream: line.stream.ok_or(WireError::Missing("stream"))?,
                route: line.route,
                event: line.event.ok_or(WireError::Missing("event"))?,
            },
            "protocol-error" => Self::ProtocolError(text(line.error)),
            "transport-error" => Self::TransportError(text(line.error)),
            _ => Self::Other(line.kind),
        })
    }
}

/// Why a reply or an event could not be used.
#[derive(Debug)]
pub enum WireError {
    /// The daemon refused, and says why.
    Refused(Box<ApiError>),
    /// It speaks another protocol or version. Versions are not negotiated.
    OtherApi {
        protocol: String,
        version: u32,
    },
    Missing(&'static str),
    Json(serde_json::Error),
}

impl fmt::Display for WireError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(error) => write!(formatter, "{}: {}", error.code, error.message),
            Self::OtherApi { protocol, version } => {
                write!(formatter, "the daemon speaks {protocol} {version}")
            }
            Self::Missing(field) => write!(formatter, "the field `{field}` is missing"),
            Self::Json(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for WireError {}

/// Without what came. `serde_json` quotes it, this error goes into logs, and it can be a
/// password.
impl From<serde_json::Error> for WireError {
    fn from(error: serde_json::Error) -> Self {
        let text = error.to_string();
        let names_only = text.starts_with("missing field") || text.starts_with("duplicate field");
        if !error.is_data() || names_only {
            return Self::Json(error);
        }
        let place = format!("at line {} column {}", error.line(), error.column());
        // `serde` ends these with what belongs there; what came is before that.
        let kinds = ["invalid ", "unknown variant ", "unknown field "];
        let says_kind = kinds.iter().any(|it| text.starts_with(it));
        let end = text
            .rsplit_once(", expected ")
            .filter(|_| says_kind && !text.contains(", there are no "));
        Self::Json(serde::de::Error::custom(match end {
            Some((_, expected)) => format!("a value of another kind, expected {expected}"),
            None => format!("a value that is not allowed {place}"),
        }))
    }
}

fn check(api: ApiIdentity, protocol: String, version: u32) -> Result<(), WireError> {
    if protocol == api.protocol && version == api.version {
        Ok(())
    } else {
        Err(WireError::OtherApi { protocol, version })
    }
}

/// The `data` of a daemon's reply as `T`.
pub fn read_body<T: DeserializeOwned>(api: ApiIdentity, reply: &str) -> Result<T, WireError> {
    #[derive(Deserialize)]
    struct Reply {
        protocol: String,
        version: u32,
        data: Option<Box<RawValue>>,
        error: Option<ApiError>,
    }
    let reply: Reply = serde_json::from_str(reply)?;
    check(api, reply.protocol, reply.version)?;
    if let Some(error) = reply.error {
        return Err(WireError::Refused(Box::new(error)));
    }
    let data = reply.data.ok_or(WireError::Missing("data"))?;
    Ok(serde_json::from_str(data.get())?)
}

/// What the method `C` gave: one field of `data`, or all of it, as [`Call::WHOLE_BODY`] says.
pub fn read_result<C: Call>(api: ApiIdentity, reply: &str) -> Result<C::Result, WireError>
where
    C::Result: DeserializeOwned,
{
    if C::WHOLE_BODY {
        return read_body(api, reply);
    }
    let mut body: HashMap<String, Box<RawValue>> = read_body(api, reply)?;
    let result = body
        .remove(C::RESPONSE_KEY)
        .ok_or(WireError::Missing(C::RESPONSE_KEY))?;
    Ok(serde_json::from_str(result.get())?)
}

/// The envelope of an event. What `data` holds depends on `stream` and `event`.
#[derive(Debug, Deserialize)]
pub struct ReceivedEvent {
    protocol: String,
    version: u32,
    pub stream: String,
    pub event: String,
    pub subscription_id: Option<String>,
    pub request_id: Option<String>,
    pub data: Box<RawValue>,
    pub error: Option<ApiError>,
}

impl ReceivedEvent {
    pub fn parse(api: ApiIdentity, event: &str) -> Result<Self, WireError> {
        let mut event: Self = serde_json::from_str(event)?;
        check(api, std::mem::take(&mut event.protocol), event.version)?;
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read_back_as_they_were_written() -> serde_json::Result<()> {
        for text in [
            r#"{"id":"1","method":"m","op":"call","params":{"b":1,"a":2}}"#,
            r#"{"id":"1","method":"m","op":"call","params":null,"route":{"consumerId":"c","localId":"l","generation":1,"kind":"call"}}"#,
            r#"{"id":"1","op":"subscribe","route":{"consumerId":"c","localId":"l","generation":1,"kind":"subscription"},"streams":["a","b"]}"#,
            r#"{"id":"1","op":"cancel","request_id":"r"}"#,
            r#"{"id":"1","op":"release"}"#,
            r#"{"id":"1","op":"shutdown"}"#,
        ] {
            let message: ClientMessage = serde_json::from_str(text)?;
            let written = serde_json::to_string(&message)?;
            assert_eq!(serde_json::from_str::<ClientMessage>(&written)?, message);
            let value = |text: &str| serde_json::from_str::<serde_json::Value>(text);
            assert_eq!(value(&written)?, value(text)?);
        }
        Ok(())
    }

    #[test]
    fn a_result_is_one_field_or_the_whole_body() -> Result<(), WireError> {
        struct Field;
        impl Call for Field {
            const NAME: &'static str = "n";
            const RESPONSE_KEY: &'static str = "n";
            type Params = ();
            type Result = u8;
        }
        struct Whole;
        impl Call for Whole {
            const NAME: &'static str = "n";
            const RESPONSE_KEY: &'static str = "n";
            const WHOLE_BODY: bool = true;
            type Params = ();
            type Result = HashMap<String, u8>;
        }
        let api = ApiIdentity::new("x", 1);
        let reply = r#"{"protocol":"x","version":1,"ok":true,"data":{"n":1,"beside":2}}"#;
        assert_eq!(read_result::<Field>(api, reply)?, 1);
        assert_eq!(read_result::<Whole>(api, reply)?["beside"], 2);
        Ok(())
    }

    /// The shell writes these errors into its log. What came can be a password.
    #[test]
    fn what_cannot_be_read_is_not_repeated() {
        for line in [
            r#""{\"password\":\"made-up-password\"}""#,
            r#"{"kind":"response","id":90210733}"#,
            r#"{"kind":90210733}"#,
            r#"{"kind":"event","stream":"s","event":{},"route":{"made-up-password":1}}"#,
        ] {
            let error = ServerMessage::parse(line).unwrap_err();
            for said in [error.to_string(), format!("{error:?}")] {
                let quoted = said.contains("made-up-password") || said.contains("90210733");
                assert!(!quoted, "{said}");
            }
        }
        let reply = r#"{"protocol":"x","version":1,"ok":true,"data":"made-up-password"}"#;
        let error = read_body::<u8>(ApiIdentity::new("x", 1), reply).unwrap_err();
        let said = error.to_string();
        assert_eq!(
            said,
            "a value of another kind, expected u8 at line 1 column 18"
        );
        // The value can look like the end of the error.
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Nothing {}
        let reply =
            r#"{"protocol":"x","version":1,"ok":true,"data":{"a, expected made-up-password":1}}"#;
        let error = read_body::<Nothing>(ApiIdentity::new("x", 1), reply).unwrap_err();
        let said = error.to_string();
        assert!(
            said.starts_with("a value that is not allowed at line 1"),
            "{said}"
        );
        let error = ServerMessage::parse(r#"{"id":"1"}"#).unwrap_err();
        assert!(error.to_string().starts_with("missing field `kind`"));
    }

    #[test]
    fn every_kind_of_line_is_read() -> Result<(), WireError> {
        let ServerMessage::Response { id, route, result } = ServerMessage::parse(
            r#"{"id":"c","kind":"response","ok":true,"response":{"protocol":"x","version":1,"ok":true,"data":{"n":1}},"route":{"consumerId":"view","generation":3,"kind":"call","localId":"l"}}"#,
        )?
        else {
            panic!("a response");
        };
        assert_eq!((id.as_str(), route.unwrap().generation), ("c", 3));
        let reply = result.unwrap();
        let body: HashMap<String, u8> = read_body(ApiIdentity::new("x", 1), reply.get())?;
        assert_eq!(body["n"], 1);
        for other in [ApiIdentity::new("x", 2), ApiIdentity::new("y", 1)] {
            let error = read_body::<HashMap<String, u8>>(other, reply.get()).unwrap_err();
            assert_eq!(error.to_string(), "the daemon speaks x 1");
        }
        let line = r#"{"error":"unavailable","id":"c","kind":"response","ok":false,"outcome":"outcome-unknown"}"#;
        let ServerMessage::Response {
            result: Err(refusal),
            ..
        } = ServerMessage::parse(line)?
        else {
            panic!("a refusal");
        };
        assert_eq!(refusal.outcome.as_deref(), Some("outcome-unknown"));
        assert!(matches!(
            ServerMessage::parse(r#"{"event":{"a":1},"kind":"event","stream":"plain"}"#)?,
            ServerMessage::Event { stream, .. } if stream == "plain"
        ));
        assert!(matches!(
            ServerMessage::parse(r#"{"error":"bad","kind":"protocol-error"}"#)?,
            ServerMessage::ProtocolError(error) if error == "bad"
        ));
        assert!(matches!(
            ServerMessage::parse(r#"{"error":"gone","kind":"transport-error","outcome":"transport-generation-failure"}"#)?,
            ServerMessage::TransportError(error) if error == "gone"
        ));
        // From a newer daemon.
        assert!(matches!(
            ServerMessage::parse(r#"{"kind":"greeting","new":[]}"#)?,
            ServerMessage::Other(kind) if kind == "greeting"
        ));
        Ok(())
    }
}
