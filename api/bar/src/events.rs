//! The events of the subscriptions, for the daemon to write and for callers to read.
use serde::Serialize;
use serde_json::{Value, json};
use shelllist_daemon_core::{
    Correlation, ReceivedEvent, WireError,
    wire::{Event as Envelope, Gap},
};

use crate::{API, Publication, snapshot::State, stream};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Subscribed,
    Changed,
    Gap,
}

impl Kind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Subscribed => "subscribed",
            Self::Changed => "changed",
            Self::Gap => "gap",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Data {
    /// The state when the subscription began: the first event of every stream.
    Subscribed(State),
    /// The whole new state.
    Changed(State),
    /// States were lost. Read the state anew with [`crate::snapshot::ReadSnapshot`].
    Gap(Gap),
}

impl Data {
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Subscribed(_) => Kind::Subscribed,
            Self::Changed(_) => Kind::Changed,
            Self::Gap(_) => Kind::Gap,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub stream: String,
    pub subscription_id: String,
    pub data: Data,
}

impl Event {
    /// Reads the `event` of a [`crate::ServerMessage::Event`]. `None` is an event that
    /// this version has no type for, to be passed over: of a newer daemon, or of a
    /// stream that is not in [`State::STREAMS`].
    pub fn parse(event: &str) -> Result<Option<Self>, WireError> {
        let event = ReceivedEvent::parse(API, event)?;
        let data = event.data.get();
        let state = |data| State::read(&event.stream, data);
        let data = match event.event.as_str() {
            "subscribed" => state(data)?.map(Data::Subscribed),
            "changed" => state(data)?.map(Data::Changed),
            "gap" => Some(Data::Gap(serde_json::from_str(data)?)),
            _ => None,
        };
        let Some(data) = data else {
            return Ok(None);
        };
        Ok(Some(Self {
            subscription_id: event
                .subscription_id
                .ok_or(WireError::Missing("subscription_id"))?,
            stream: event.stream,
            data,
        }))
    }

    /// What is sent, with sorted keys. The daemon writes the same text from a state that
    /// it encodes once for all subscribers.
    pub fn into_value(self) -> Value {
        Envelope::new(
            API,
            &self.stream,
            self.data.kind().as_str(),
            Correlation::Subscription(&self.subscription_id),
            self.data,
        )
        .into_value()
        .expect("serializable bar event")
    }
}

/// The schema of a type as it is sent.
pub fn schema<T: schemars::JsonSchema>() -> Value {
    shelllist_daemon_core::method_schemas::<(), T>()["result_schema"].take()
}

/// The entry of a stream in the published contract, with sorted keys. `state` is the
/// schema of a state that has no type here yet, for the streams that publish one.
pub fn registry(stream: &stream::Stream, state: Option<Value>) -> Value {
    let state = state.or_else(|| State::schema(stream.name));
    let mut state = state.unwrap_or_else(|| {
        json!({"type":"object", "properties":{"available":{"type":"boolean"}}, "required":["available"]})
    });
    state["properties"]["_publication"] = schema::<Publication>();
    state["required"]
        .as_array_mut()
        .expect("projection required fields")
        .push(json!("_publication"));
    let mut entry = json!({
        "name": stream.name,
        "events": [
            {"name":Kind::Subscribed.as_str(), "data_schema":state},
            {"name":Kind::Changed.as_str(), "data_schema":state},
            {"name":Kind::Gap.as_str(), "data_schema":schema::<Gap>()}
        ],
        "delivery": if stream.ordered { "ordered-state" } else { "replaceable-state" },
        "initial": "snapshot-under-commit-lock",
        "recovery": {"method": "bar.snapshot", "params": {"streams": [stream.name]}}
    });
    entry.sort_all_objects();
    entry
}
