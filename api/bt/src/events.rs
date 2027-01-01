//! The events of the subscriptions, for the daemon to write and for callers to read.
use std::{borrow::Cow, sync::Arc};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    ApiError, Correlation, ReceivedEvent, WireError,
    wire::{Event as Envelope, Gap},
};

use crate::{
    API, audio,
    model::{Snapshot, Watermark},
    requests::{ObexEvent, OperationEvent, PairingEvent, ScanEvent},
    stream,
};

pub const SUBSCRIBED: &str = "subscribed";
pub const CHANGED: &str = "changed";
pub const LOADING: &str = "loading";
pub const UNAVAILABLE: &str = "unavailable";
pub const GAP: &str = "gap";

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    /// `subscribed`, the first event, and `changed`: the whole state.
    Snapshot(StateData),
    /// The daemon has only just started. A state follows.
    Loading(Watermark),
    /// There is no state now, and why. One follows when there is again.
    Unavailable(Watermark, ApiError),
    /// `subscribed` and `changed` of the audio stream. While it is loading, that stream
    /// says [`Data::Unavailable`] with the code `snapshot-loading`.
    Audio(AudioData),
    Pairing(PairingEvent),
    Operation(OperationEvent),
    Scan(ScanEvent),
    Obex(ObexEvent),
    /// Events were lost: ask `bluetooth.requests.snapshot`.
    Gap(Gap),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateData {
    pub snapshot: Arc<Snapshot>,
    pub state: Watermark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioData {
    pub audio_devices: Vec<audio::Device>,
    pub state: Watermark,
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

    /// What the socket sends, with sorted keys.
    pub fn into_value(self) -> Value {
        let event = self.envelope().into_value();
        event.expect("serializable bt-api event")
    }

    /// What the signal on D-Bus carries: the same event, but of the keys only those inside
    /// `data` are sorted.
    pub fn into_bus_text(self) -> String {
        serde_json::to_string(&self.envelope()).expect("serializable bt-api event")
    }

    fn envelope(self) -> Envelope<Value> {
        let (data, error) = match self.data {
            Data::Snapshot(data) => (serde_json::to_value(data), None),
            Data::Loading(state) => (Ok(json!({"state": state, "status": LOADING})), None),
            Data::Unavailable(state, error) => (Ok(json!({ "state": state })), Some(error)),
            Data::Audio(data) => (serde_json::to_value(data), None),
            Data::Pairing(data) => (serde_json::to_value(data), None),
            Data::Operation(data) => (serde_json::to_value(data), None),
            Data::Scan(data) => (serde_json::to_value(data), None),
            Data::Obex(data) => (serde_json::to_value(data), None),
            Data::Gap(data) => (serde_json::to_value(data), None),
        };
        let correlation = Correlation::Subscription(&self.subscription_id);
        let mut data = data.expect("serializable bt-api event");
        data.sort_all_objects();
        let event = Envelope::new(API, &self.stream, &self.name, correlation, data);
        match error {
            Some(error) => event.with_error(error),
            None => event,
        }
    }
}

impl Event<'static> {
    /// Reads the `event` of a [`crate::ServerMessage::Event`]. `None` is an event of a
    /// newer daemon that this version does not know, to be passed over.
    ///
    /// # Errors
    /// The text is not an event of this daemon.
    pub fn parse(event: &str) -> Result<Option<Self>, WireError> {
        #[derive(Deserialize)]
        struct State {
            state: Watermark,
        }
        fn read<T: DeserializeOwned>(text: &str, data: fn(T) -> Data) -> Result<Data, WireError> {
            Ok(data(serde_json::from_str(text)?))
        }
        let event = ReceivedEvent::parse(API, event)?;
        let (stream, name) = (event.stream.as_str(), event.event.as_str());
        if !names(stream).contains(&name) {
            return Ok(None);
        }
        let text = event.data.get();
        let data = match (stream, name) {
            (_, GAP) => read(text, Data::Gap)?,
            (_, LOADING) => read(text, |data: State| Data::Loading(data.state))?,
            (_, UNAVAILABLE) => {
                let State { state } = serde_json::from_str(text)?;
                Data::Unavailable(state, event.error.ok_or(WireError::Missing("error"))?)
            }
            (stream::CHANGED, _) => read(text, Data::Snapshot)?,
            (stream::AUDIO, _) => read(text, Data::Audio)?,
            (stream::PAIRING, _) => read(text, Data::Pairing)?,
            (stream::OPERATION, _) => read(text, Data::Operation)?,
            (stream::SCAN, _) => read(text, Data::Scan)?,
            _ => read(text, Data::Obex)?,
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

/// The names of the events of a stream.
pub fn names(stream: &str) -> &'static [&'static str] {
    use crate::requests::event::{
        ANSWERED, AUTHORIZATION_REQUESTED, CANCELLED, COMPLETED, DISPLAY, FAILED, PROGRESS, QUEUED,
        REQUESTED, STARTED,
    };
    match stream {
        stream::CHANGED => &[SUBSCRIBED, CHANGED, LOADING, UNAVAILABLE],
        stream::PAIRING => &[REQUESTED, DISPLAY, ANSWERED, CANCELLED, GAP],
        stream::OPERATION => &[STARTED, PROGRESS, COMPLETED, FAILED, CANCELLED, GAP],
        stream::SCAN => &[STARTED, COMPLETED, FAILED, CANCELLED, GAP],
        stream::OBEX => &[
            AUTHORIZATION_REQUESTED,
            QUEUED,
            PROGRESS,
            COMPLETED,
            FAILED,
            CANCELLED,
            GAP,
        ],
        stream::AUDIO => &[SUBSCRIBED, CHANGED, UNAVAILABLE],
        _ => &[],
    }
}
