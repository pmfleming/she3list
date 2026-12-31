//! The events of the subscriptions, for the daemon to write and for callers to read.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    ApiError, Correlation, ReceivedEvent, WireError,
    wire::{Event as Envelope, Gap},
};

use crate::{
    API,
    model::{Operation, Seal, status},
    replies::{PauseReply, Session},
    stream,
};

/// The history is another one: ask again. Which entries changed is not said.
///
/// After lost events there is only `skipped`, and no observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryChange {
    /// Always `reset`.
    pub change: Cow<'static, str>,
    /// `initial` in the first event of a subscription, `lagged` after lost ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Cow<'static, str>>,
    /// How many were lost, as a decimal number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// The same number as `snapshot_revision` of a page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_revision: Option<String>,
    #[serde(default, rename = "_history", skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

impl HistoryChange {
    pub fn observed(history_revision: String, seal: Seal) -> Self {
        Self {
            change: "reset".into(),
            reason: None,
            skipped: None,
            history_revision: Some(history_revision),
            seal: Some(seal),
        }
    }

    pub fn lagged(skipped: u64) -> Self {
        Self {
            change: "reset".into(),
            reason: Some("lagged".into()),
            skipped: Some(skipped.to_string()),
            history_revision: None,
            seal: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationData {
    pub operation: Operation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionData {
    pub session: Session,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    /// The first event of every stream.
    Subscribed,
    History(HistoryChange),
    /// The history cannot be read now. A `reset` follows when it can again.
    Unavailable(ApiError),
    /// An operation of this connection. On the capture stream a screenshot, on the
    /// session stream an action that pastes.
    Operation(OperationData),
    /// Somebody paused or resumed capture. Every connection gets it.
    Paused(PauseReply),
    /// A session of this connection.
    Session(SessionData),
    /// Events were lost: ask for the status of the operations that are still open.
    Gap(Gap),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event<'a> {
    pub stream: Cow<'a, str>,
    pub name: Cow<'a, str>,
    pub subscription_id: Cow<'a, str>,
    pub data: Data,
}

impl<'a> Event<'a> {
    pub fn new(stream: &'a str, name: &'a str, subscription_id: &'a str, data: Data) -> Self {
        Self {
            stream: stream.into(),
            name: name.into(),
            subscription_id: subscription_id.into(),
            data,
        }
    }

    /// What is sent, with sorted keys.
    pub fn into_value(self) -> Value {
        let (data, error) = match self.data {
            Data::Subscribed => (Ok(json!({})), None),
            Data::Unavailable(error) => (Ok(json!({})), Some(error)),
            Data::History(data) => (serde_json::to_value(data), None),
            Data::Operation(data) => (serde_json::to_value(data), None),
            Data::Paused(data) => (serde_json::to_value(data), None),
            Data::Session(data) => (serde_json::to_value(data), None),
            Data::Gap(data) => (serde_json::to_value(data), None),
        };
        let correlation = Correlation::Subscription(&self.subscription_id);
        data.and_then(|data| {
            let mut event = Envelope::new(API, &self.stream, &self.name, correlation, data);
            if let Some(error) = error {
                event = event.with_error(error);
            }
            event.into_value()
        })
        .expect("serializable clip-api event")
    }
}

impl Event<'static> {
    /// Reads the `event` of a [`crate::ServerMessage::Event`]. `None` is an event of a
    /// newer daemon that this version does not know, to be passed over.
    pub fn parse(event: &str) -> Result<Option<Self>, WireError> {
        /// `clipboard.capture.changed` and `clipboard.session` carry the body of the
        /// reply that caused them.
        #[derive(Deserialize)]
        struct Body {
            operation: Option<Operation>,
            session: Option<Session>,
        }
        let event = ReceivedEvent::parse(API, event)?;
        let text = event.data.get();
        let data = match (event.stream.as_str(), event.event.as_str()) {
            (_, "subscribed") => Data::Subscribed,
            (stream::HISTORY | stream::CURRENT, "unavailable") => {
                Data::Unavailable(event.error.ok_or(WireError::Missing("error"))?)
            }
            (stream::HISTORY, "reset") | (stream::CURRENT, "changed") => {
                Data::History(serde_json::from_str(text)?)
            }
            (stream::OPERATION | stream::CAPTURE | stream::SESSION, "gap") => {
                Data::Gap(serde_json::from_str(text)?)
            }
            (stream::OPERATION, name) if status::ALL.contains(&name) => {
                Data::Operation(serde_json::from_str(text)?)
            }
            (stream::CAPTURE, "changed") => match serde_json::from_str(text)? {
                Body {
                    operation: Some(operation),
                    ..
                } => Data::Operation(OperationData { operation }),
                _ => Data::Paused(serde_json::from_str(text)?),
            },
            (stream::SESSION, "completed" | "fallback" | status::PASTE_PREPARED) => {
                match serde_json::from_str(text)? {
                    Body {
                        operation: Some(operation),
                        ..
                    } => Data::Operation(OperationData { operation }),
                    Body {
                        session: Some(session),
                        ..
                    } => Data::Session(SessionData { session }),
                    _ => return Err(WireError::Missing("session")),
                }
            }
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

/// The names of the events in the frozen contract. It says more and less than is sent:
///
/// * `added`, `replaced`, `removed` and `progress` are never sent.
/// * `clipboard.operation` also has `subscribed` and `paste-prepared`.
pub(crate) fn registry(stream: &str) -> Value {
    let events: &[&str] = match stream {
        stream::HISTORY => &[
            "subscribed",
            "added",
            "replaced",
            "removed",
            "reset",
            "unavailable",
        ],
        stream::CURRENT => &["subscribed", "changed", "unavailable"],
        stream::OPERATION => &[
            "started",
            "progress",
            "completed",
            "failed",
            "cancelled",
            "unknown",
            "gap",
        ],
        stream::CAPTURE => &["subscribed", "changed", "gap"],
        stream::SESSION => &[
            "subscribed",
            "paste-prepared",
            "completed",
            "fallback",
            "gap",
        ],
        _ => &[],
    };
    json!({"name":stream, "events":events})
}
