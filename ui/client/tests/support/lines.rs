//! A made-up daemon that speaks lines of JSON, for the tests of that transport. It is no
//! real one, so that these tests stay as they are while one daemon after the other leaves
//! JSON. They go with the last.

use serde::Serialize;
use serde_json::{Value, json};
use shelllist_daemon_core::{
    ApiError, ApiIdentity, Call, CallTo, Correlation, ReceivedEvent, Target, WireError,
    event_message, wire,
};

pub const API: ApiIdentity = ApiIdentity::new("lines-api", 1);
pub const CHANGES: &str = "lines.changed";

#[derive(Debug, Clone, Copy)]
pub struct LinesDaemon;

impl Target for LinesDaemon {
    const API: ApiIdentity = API;
    const SOCKET: &'static str = "lines-daemon";
}

/// Asks for a number.
pub struct Revision;

impl Call for Revision {
    const NAME: &'static str = "lines.revision";
    const RESPONSE_KEY: &'static str = "revision";
    type Params = Value;
    type Result = u64;
}
impl CallTo<LinesDaemon> for Revision {}

/// Sends as much as one likes.
pub struct Write;

#[derive(Serialize)]
pub struct WriteParams {
    pub text: String,
}

impl Call for Write {
    const NAME: &'static str = "lines.write";
    const RESPONSE_KEY: &'static str = "revision";
    type Params = WriteParams;
    type Result = u64;
}
impl CallTo<LinesDaemon> for Write {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The first of every stream.
    Subscribed,
    /// The new number.
    Changed(u64),
}

impl Event {
    pub fn parse(event: &str) -> Result<Option<Self>, WireError> {
        #[derive(serde::Deserialize)]
        struct Changed {
            revision: u64,
        }
        let event = ReceivedEvent::parse(API, event)?;
        Ok(match event.event.as_str() {
            "subscribed" => Some(Self::Subscribed),
            "changed" => {
                let data: Changed = serde_json::from_str(event.data.get())?;
                Some(Self::Changed(data.revision))
            }
            _ => None,
        })
    }
}

/// The event `name` as the daemon writes it.
pub fn event(subscription: &str, name: &str, data: Value) -> Value {
    let correlation = Correlation::Subscription(subscription);
    let event = wire::Event::new(API, CHANGES, name, correlation, data);
    event_message(CHANGES, event.into_value().unwrap())
}

pub fn changed(subscription: &str, revision: u64) -> Value {
    event(subscription, "changed", json!({"revision": revision}))
}

pub fn success(data: Value) -> Value {
    shelllist_daemon_core::success(API, data)
}

pub fn subscribed(subscription: &str) -> Value {
    success(json!({"subscription": {"id": subscription}}))
}

pub fn refusal(code: &str, message: &str) -> Value {
    shelllist_daemon_core::error(API, ApiError::new(code, message).with_retryable(false))
}
