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
            encode(&initial_stream_data(stream, snapshot)),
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
        Self::new(stream, Kind::Gap, subscription_id, encode(&gap))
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

/// A value tree's text. It leaves the order of the keys to `serde_json`, which sorts them
/// in a build without `preserve_order`, and the daemon has no other.
fn encode(value: &Value) -> Arc<RawValue> {
    serde_json::value::to_raw_value(value)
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
    use super::{Event, Value, initial_stream_data, project, snapshot, stream};
    use crate::{examples, model::BarSnapshot, protocol::STREAMS, state::StateStore};
    use bar_api::events::{self, Data};
    use std::collections::BTreeMap;

    const SUBSCRIPTION: &str = "subscription-1";

    /// What is committed, what a new subscriber gets and what a snapshot has are one state,
    /// also of the streams that have no type yet.
    #[tokio::test]
    async fn a_commit_a_subscription_and_a_snapshot_give_the_same_state_of_every_stream() {
        let state = StateStore::default();
        let (initial, mut changes) = state.snapshot_and_subscribe().await;
        examples::publish(&state, examples::snapshot()).await;
        let mut changed = BTreeMap::new();
        while let Ok(change) = changes.try_recv() {
            let event = Event::changed(SUBSCRIPTION, change);
            changed.insert(event.stream().to_owned(), event.into_value());
        }
        assert!(
            changed.keys().eq(STREAMS
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>())
        );
        let now = state.snapshot().await;
        let all = snapshot(&now);
        for name in STREAMS {
            let spec = stream::find(name).unwrap();
            let state = project(spec, &now);
            let changed = &changed[*name];
            assert_eq!(changed["event"], "changed");
            assert_eq!(changed["stream"], *name);
            assert_eq!(changed["subscription_id"], SUBSCRIPTION);
            assert_eq!(changed["data"], state, "{name}");
            let subscribed = Event::subscribed(name, SUBSCRIPTION, &now).into_value();
            assert_eq!(subscribed["event"], "subscribed");
            assert_eq!(subscribed["data"], state, "{name}");
            assert_eq!(all["data"]["snapshot"][spec.snapshot_key], state, "{name}");
            let before = initial_stream_data(name, &initial);
            if *name != stream::THEME {
                assert_eq!(before["available"], false, "{name}");
            }
        }
        assert_eq!(initial.theme, crate::theme::ThemeRoles::default());
        // The store counts these itself.
        assert_eq!((now.workarea.revision, now.compositor.revision), (1, 1));
    }

    #[test]
    fn a_gap_says_how_many_states_were_lost() {
        for name in STREAMS {
            let event = Event::lagged(name, SUBSCRIPTION, 4).into_value();
            let event = events::Event::parse(&event.to_string()).unwrap().unwrap();
            assert_eq!(event.stream, *name);
            let Data::Gap(gap) = event.data else {
                panic!("{event:?}");
            };
            assert_eq!(gap.dropped_events, "4");
        }
    }

    #[test]
    fn a_stream_that_nobody_has_has_no_state() {
        let state = initial_stream_data("unknown.changed", &BarSnapshot::default());
        assert_eq!(state, Value::Null);
    }
}
