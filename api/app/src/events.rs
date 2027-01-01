//! The events of the subscriptions, for the daemon to write and for callers to read.
use std::borrow::Cow;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    Correlation, ReceivedEvent, WireError,
    persistence::PersistenceData,
    wire::{Event as Envelope, Gap},
};

use crate::{
    API, json_revision,
    model::{OperationResult, status},
    stream,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OperationData<'a> {
    pub operation: Cow<'a, OperationResult>,
}

// The revisions when a subscription begins. A doc comment here would be in the schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribedData {
    pub catalog_revision: u64,
    pub window_revision: u64,
    pub settings_revision: u64,
    pub runtime_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedData {
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Data<'a> {
    /// The first event of every stream.
    Subscribed(SubscribedData),
    /// Something changed: ask again. The event does not say what.
    Changed(ChangedData),
    /// An operation of this connection moved on.
    Operation(Box<OperationData<'a>>),
    /// Whether the daemon can keep its data, whenever that changes and right after
    /// `subscribed`.
    Persistence(Box<PersistenceData>),
    /// Events were lost: ask for the status of the operations that are still open.
    Gap(Gap),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event<'a> {
    pub stream: Cow<'a, str>,
    pub name: Cow<'a, str>,
    pub subscription_id: Cow<'a, str>,
    pub data: Data<'a>,
}

impl<'a> Event<'a> {
    pub fn subscribed(stream: &'a str, subscription_id: &'a str, data: SubscribedData) -> Self {
        let data = SubscribedData {
            catalog_revision: json_revision(data.catalog_revision),
            window_revision: json_revision(data.window_revision),
            settings_revision: json_revision(data.settings_revision),
            runtime_revision: json_revision(data.runtime_revision),
        };
        Self::new(
            stream,
            "subscribed",
            subscription_id,
            Data::Subscribed(data),
        )
    }

    pub fn changed(stream: &'a str, subscription_id: &'a str, revision: u64) -> Self {
        let revision = json_revision(revision);
        let data = Data::Changed(ChangedData { revision });
        Self::new(stream, "changed", subscription_id, data)
    }

    pub fn operation(subscription_id: &'a str, operation: &'a OperationResult) -> Self {
        let data = Data::Operation(Box::new(OperationData {
            operation: Cow::Borrowed(operation),
        }));
        Self::new(stream::OPERATION, &operation.status, subscription_id, data)
    }

    pub fn operation_gap(subscription_id: &'a str, dropped_events: u64) -> Self {
        let data = Data::Gap(Gap::lagged(dropped_events));
        Self::new(stream::OPERATION, "gap", subscription_id, data)
    }

    pub fn persistence(subscription_id: &'a str, data: PersistenceData) -> Self {
        let data = Data::Persistence(Box::new(data));
        Self::new(stream::PERSISTENCE, "changed", subscription_id, data)
    }

    fn new(stream: &'a str, name: &'a str, subscription_id: &'a str, data: Data<'a>) -> Self {
        Self {
            stream: Cow::Borrowed(stream),
            name: Cow::Borrowed(name),
            subscription_id: Cow::Borrowed(subscription_id),
            data,
        }
    }

    /// What is sent, with sorted keys.
    pub fn into_value(self) -> Value {
        Envelope::new(
            API,
            &self.stream,
            &self.name,
            Correlation::Subscription(&self.subscription_id),
            self.data,
        )
        .into_value()
        .expect("serializable app event")
    }
}

impl Event<'static> {
    /// Reads the `event` of a [`crate::ServerMessage::Event`]. `None` is an event of a
    /// newer daemon that this version does not know, to be passed over.
    pub fn parse(event: &str) -> Result<Option<Self>, WireError> {
        let event = ReceivedEvent::parse(API, event)?;
        let data = event.data.get();
        let data = match (event.stream.as_str(), event.event.as_str()) {
            (_, "subscribed") => Data::Subscribed(serde_json::from_str(data)?),
            (stream::OPERATION, "gap") => Data::Gap(serde_json::from_str(data)?),
            (stream::OPERATION, name) if status::ALL.contains(&name) => {
                Data::Operation(serde_json::from_str(data)?)
            }
            (
                stream::APPLICATIONS | stream::WINDOWS | stream::CATALOG | stream::RESOURCES,
                "changed",
            ) => Data::Changed(serde_json::from_str(data)?),
            (stream::PERSISTENCE, "changed") => Data::Persistence(serde_json::from_str(data)?),
            _ => return Ok(None),
        };
        Ok(Some(Self {
            stream: event.stream.into(),
            name: event.event.into(),
            subscription_id: event
                .subscription_id
                .ok_or(WireError::Missing("subscription_id"))?
                .into(),
            data,
        }))
    }
}

fn schema<T: JsonSchema>() -> Value {
    shelllist_daemon_core::method_schemas::<(), T>()["result_schema"].take()
}

pub(crate) fn registry(stream: &str) -> Value {
    let mut events = vec![json!({"name":"subscribed", "data_schema":schema::<SubscribedData>()})];
    let semantics = match stream {
        stream::OPERATION => {
            for name in status::ALL {
                events.push(json!({"name":name, "data_schema":schema::<OperationData<'_>>()}));
            }
            events.push(json!({"name":"gap", "data_schema":schema::<Gap>()}));
            "transitions"
        }
        stream::PERSISTENCE => {
            events.push(json!({"name":"changed", "data_schema":schema::<PersistenceData>()}));
            "state"
        }
        _ => {
            events.push(json!({"name":"changed", "data_schema":schema::<ChangedData>()}));
            "invalidation"
        }
    };
    json!({"name":stream, "semantics":semantics, "events":events})
}
