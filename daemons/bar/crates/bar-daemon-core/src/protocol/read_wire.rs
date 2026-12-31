//! Read-only bar-api v1 envelopes, shared by live dispatch and contract fixtures.
use bar_api::{
    API,
    events::Kind,
    stream::{self, Stream},
};
use serde_json::{Value, to_value, value::RawValue};
use shelllist_daemon_core::{
    Correlation,
    wire::{Gap, SharedEvent},
};
use std::sync::Arc;

use crate::{model::BarSnapshot, state::DomainEvent};

pub(crate) fn snapshot(snapshot: &BarSnapshot) -> Value {
    bar_api::snapshot::reply(stream::all().map(|stream| (stream, project(stream, snapshot))))
}

/// Add current cached projections without stamping/replacing effect receipts.
pub(crate) fn reconcile_reply(mut response: Value, snapshot: &BarSnapshot) -> Value {
    bar_api::replies::attach_snapshot(&mut response, |stream| project(stream, snapshot));
    response
}

/// The signal stream and envelope stream come from the same constructor.
/// Its data is JSON text: a publication's subscribers share one encoding.
pub(crate) struct Event(SharedEvent);

impl Event {
    fn new(stream: &str, kind: Kind, subscription_id: &str, data: Arc<RawValue>) -> Self {
        Self(SharedEvent::new(
            API,
            stream,
            kind.as_str(),
            Correlation::Subscription(subscription_id),
            data,
        ))
    }

    pub(crate) fn subscribed(stream: &str, subscription_id: &str, snapshot: &BarSnapshot) -> Self {
        Self::new(
            stream,
            Kind::Subscribed,
            subscription_id,
            encode(initial_stream_data(stream, snapshot)),
        )
    }

    pub(crate) fn changed(subscription_id: &str, event: DomainEvent) -> Self {
        Self::new(
            &event.stream,
            Kind::Changed,
            subscription_id,
            event.data.encoded(),
        )
    }

    pub(crate) fn lagged(stream: &str, subscription_id: &str, missed: u64) -> Self {
        let gap = to_value(Gap::lagged(missed)).expect("serializable gap");
        Self::new(stream, Kind::Gap, subscription_id, encode(gap))
    }

    pub(crate) fn stream(&self) -> &str {
        self.0.stream()
    }
    pub(crate) fn into_shared(self) -> SharedEvent {
        self.0
    }
    /// For contract fixtures: the envelope as a value tree.
    pub(crate) fn into_value(self) -> Value {
        to_value(&self.0).expect("bar event as a value")
    }
}

/// A value tree's text, keys sorted, as the envelopes have always carried it.
fn encode(mut value: Value) -> Arc<RawValue> {
    value.sort_all_objects();
    serde_json::value::to_raw_value(&value)
        .expect("serializable bar event data")
        .into()
}

/// The state of a stream as snapshots and events carry it.
pub(crate) fn project(stream: &Stream, snapshot: &BarSnapshot) -> Value {
    macro_rules! states {
        ($($stream:ident => $field:ident),+ $(,)?) => {
            match stream.name {
                $(stream::$stream => bar_api::publication::project(
                    &snapshot.$field,
                    snapshot.publications.get(stream.name),
                ),)+
                other => unreachable!("no state for {other}"),
            }
        };
    }
    if stream.name == stream::DISPLAY_POLICY {
        return bar_api::publication::project(
            &crate::display_policy::published(snapshot.display_policy.clone()),
            snapshot.publications.get(stream.name),
        );
    }
    states! {
        THEME => theme,
        ACTIVITY => activity,
        WORKSPACES => workspaces,
        WORKAREA => workarea,
        COMPOSITOR => compositor,
        MEDIA => media,
        AUDIO => audio,
        BRIGHTNESS => brightness,
        BATTERY => battery,
        POWER_PROFILE => power_profile,
        POWER_SLEEP => power_sleep,
        SLEEP_POLICY => sleep_policy,
        OSD_HARDWARE => osd_hardware,
        NOTIFICATIONS => notifications,
        NOTIFICATION_ACTIVE => notification_active,
        UPDATES => updates,
        TIMEZONE => timezone,
    }
}

pub(crate) fn initial_stream_data(stream: &str, snapshot: &BarSnapshot) -> Value {
    stream::find(stream).map_or(Value::Null, |stream| project(stream, snapshot))
}

#[cfg(test)]
mod tests {
    use super::Event;

    /// This crate is tested without the feature `preserve_order`, where the order cannot
    /// be wrong. `--features serde_json/preserve_order` turns it on, as beside GPUI.
    #[test]
    fn a_gap_is_sent_with_sorted_keys() {
        let gap = Event::lagged("media.changed", "s", 4).into_shared();
        let sent = serde_json::to_string(&gap).unwrap();
        let data = r#""data":{"dropped_events":"4","reason":"subscriber-lag"}"#;
        assert!(sent.contains(data), "{sent}");
    }
}
