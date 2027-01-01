//! The state of the streams, and the method that asks for it.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::{Map, Value, json};

use crate::{
    Published,
    activity::{ActivityState, location::TimezoneState},
    displays::DisplayPolicyState,
    events,
    notifications::{active::NotificationActiveState, settings::NotificationState},
    power::{
        battery::BatteryState,
        profile::PowerProfileState,
        sleep::{PowerSleepState, SleepPolicyState},
    },
    replies::success,
    status::{
        audio::AudioState, brightness::BrightnessState, media::MediaState,
        osd_hardware::OsdHardwareState, theme::ThemeRoles,
    },
    stream::{self, Stream},
};

/// One line for each stream: its type here is the type in snapshots and in events. With
/// `schema`, the published contract has the schema of the type.
macro_rules! states {
    ($($variant:ident($state:ty) in $field:ident, $stream:path $(, $schema:ident)?;)+) => {
        /// The state of each stream that was asked for and that the daemon has.
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        pub struct Snapshot {
            $(#[serde(default, skip_serializing_if = "Option::is_none")]
            pub $field: Option<Published<$state>>,)+
            /// The streams that have no type here yet, and those of a newer daemon.
            #[serde(flatten)]
            pub others: BTreeMap<String, Value>,
        }

        impl Snapshot {
            /// The states that have a type, each with the name of its stream.
            pub fn into_states(self) -> Vec<(&'static str, State)> {
                let states = [$(($stream, self.$field.map(|it| State::$variant(Box::new(it))))),+];
                let states = states.into_iter();
                states.filter_map(|(stream, state)| Some((stream, state?))).collect()
            }
        }

        /// The state of one stream.
        #[derive(Debug, Clone, PartialEq, Serialize)]
        #[serde(untagged)]
        pub enum State {
            $($variant(Box<Published<$state>>)),+
        }

        impl State {
            /// The streams that have a type.
            pub const STREAMS: &[&str] = &[$($stream),+];

            /// The schema that the contract has of this stream, if it has one.
            pub(crate) fn schema(stream: &str) -> Option<Value> {
                $($(if stream == $stream {
                    return Some(events::$schema::<$state>());
                })?)+
                None
            }

            /// `None` for a stream without a type.
            pub(crate) fn read(stream: &str, data: &str) -> serde_json::Result<Option<Self>> {
                Ok(match stream {
                    $($stream => Some(Self::$variant(serde_json::from_str(data)?)),)+
                    _ => None,
                })
            }
        }
    };
}

states! {
    Activity(ActivityState) in activity, stream::ACTIVITY;
    Audio(AudioState) in audio, stream::AUDIO, schema;
    Battery(BatteryState) in battery, stream::BATTERY;
    Brightness(BrightnessState) in brightness, stream::BRIGHTNESS, schema;
    DisplayPolicy(DisplayPolicyState) in display_policy, stream::DISPLAY_POLICY;
    Media(MediaState) in media, stream::MEDIA;
    NotificationActive(NotificationActiveState) in notification_active, stream::NOTIFICATION_ACTIVE;
    Notifications(NotificationState) in notifications, stream::NOTIFICATIONS;
    OsdHardware(OsdHardwareState) in osd_hardware, stream::OSD_HARDWARE;
    PowerProfile(PowerProfileState) in power_profile, stream::POWER_PROFILE, schema;
    PowerSleep(PowerSleepState) in power_sleep, stream::POWER_SLEEP;
    SleepPolicy(SleepPolicyState) in sleep_policy, stream::SLEEP_POLICY;
    Theme(ThemeRoles) in theme, stream::THEME, schema;
    Timezone(TimezoneState) in timezone, stream::TIMEZONE;
}

/// Which streams to read; without a list, all that the daemon has.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SnapshotParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streams: Option<Vec<String>>,
}

/// The refusal of a list with something else in it than the daemon's streams.
pub const INVALID_STREAMS: &str = "streams must be a list of registered bar streams";

impl<'de> Deserialize<'de> for SnapshotParams {
    /// Anything without `streams` asks for all of them, even what is no object.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut params = Value::deserialize(deserializer)?;
        let streams = params.get_mut("streams").map(Value::take);
        let streams = streams.map(serde_json::from_value).transpose();
        streams
            .map(|streams| Self { streams })
            .map_err(|_| D::Error::custom(INVALID_STREAMS))
    }
}

#[derive(Debug, Serialize)]
pub struct Reply {
    snapshot: Snapshot,
}

/// The reply with the states of these streams. The daemon has them as
/// [`crate::publication::project`] made them, so that it copies none.
pub fn reply(states: impl Iterator<Item = (&'static Stream, Value)>) -> Value {
    success(json!({ "snapshot": by_key(states) }))
}

pub(crate) fn by_key(states: impl Iterator<Item = (&'static Stream, Value)>) -> Map<String, Value> {
    states
        .map(|(stream, state)| (stream.snapshot_key.into(), state))
        .collect()
}

shelllist_daemon_core::declare_api! {
    daemons: [
        crate::BarDaemon,
        crate::NotificationDaemon,
        crate::PowerDaemon,
        crate::CompositorDaemon,
        crate::ActivityDaemon
    ];
    reply: Reply;
    ReadSnapshot {
        name: "bar.snapshot", params: SnapshotParams, result: Snapshot, handler: snapshot,
        reply: |snapshot| Reply { snapshot }, response_key: "snapshot",
        example: SnapshotParams { streams: Some(vec![stream::MEDIA.into()]) },
        registry: json!({
            "params": {},
            "optional_params": { "streams": "registered stream names; omitted means full snapshot" },
            "result": "snapshot",
        }),
    }
}
