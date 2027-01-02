//! What callers are told of the states in the store, as the bodies of their events.
//!
//! A state is written once for all who watch, and only when somebody does. Of most streams
//! only the newest state counts. Of the others, where a caller wants to see every step, 128 are
//! kept here until its connection takes them, and the connection keeps some too. A caller that
//! falls behind further is told that it missed some, and gets the newest state.
use std::{collections::BTreeMap, sync::Arc};

use bar_api::{
    activity::{
        ActivityChanged, ActivityState,
        location::{TimezoneChanged, TimezoneState},
    },
    compositor::{
        PreferenceState, PreferencesChanged, WorkAreaChanged, WorkAreaState,
        displays::{DisplayPolicyState, DisplaysChanged},
        workspaces::{WorkspaceState, WorkspacesChanged},
    },
    notifications::{
        active::{NotificationActiveChanged, NotificationActiveState},
        settings::{NotificationState, NotificationsChanged},
    },
    power::{
        battery::{BatteryChanged, BatteryState},
        profile::{PowerProfileChanged, PowerProfileState},
        sleep::{PowerSleepChanged, PowerSleepState, SleepPolicyChanged, SleepPolicyState},
    },
    published::{Publication, Published},
    status::{
        HardwareChanged, OsdHardwareState,
        audio::{AudioChanged, AudioState},
        brightness::{BrightnessChanged, BrightnessState},
        media::{MediaChanged, MediaState},
        theme::{ThemeChanged, ThemeRoles},
    },
};
use futures::{StreamExt as _, stream};
use shelllist_daemon_core::{
    api::{Watch, ended},
    socket::{Body, CannotWrite, Ended, Refused},
};
use shelllist_daemon_tokio::frames::Change;
use tokio::sync::{
    broadcast::{self, error::RecvError},
    watch,
};

use super::health::Observed;
use crate::model::BarSnapshot;

/// A stream that tells a state of the store.
pub(crate) trait Stated: Watch<State = Published<Self::Value>> {
    type Value: Observed;
    fn of(snapshot: &BarSnapshot) -> Self::Value;
}

macro_rules! stated {
    ($($stream:ident is $state:ty: $channel:ident, |$snapshot:ident| $value:expr;)+) => {
        $(impl Stated for $stream {
            type Value = $state;
            fn of($snapshot: &BarSnapshot) -> $state {
                $value
            }
        })+

        pub(super) fn all() -> BTreeMap<&'static str, Feed> {
            [$(($stream::NAME, Feed {
                write: write::<$stream>,
                channel: Channel::$channel(),
            })),+].into()
        }
    };
}

stated! {
    ActivityChanged is ActivityState: newest, |s| s.activity.clone();
    TimezoneChanged is TimezoneState: newest, |s| s.timezone.clone();
    WorkspacesChanged is WorkspaceState: newest, |s| s.workspaces.clone();
    WorkAreaChanged is WorkAreaState: newest, |s| s.workarea.clone();
    PreferencesChanged is PreferenceState: newest, |s| s.compositor.clone();
    DisplaysChanged is DisplayPolicyState: newest, |s|
        crate::display_policy::published(s.display_policy.clone());
    NotificationsChanged is NotificationState: newest, |s| s.notifications.clone();
    NotificationActiveChanged is NotificationActiveState: newest, |s| s.notification_active.clone();
    BatteryChanged is BatteryState: every, |s| s.battery.clone();
    PowerProfileChanged is PowerProfileState: newest, |s| s.power_profile.clone();
    PowerSleepChanged is PowerSleepState: every, |s| s.power_sleep.clone();
    SleepPolicyChanged is SleepPolicyState: newest, |s| s.sleep_policy.clone();
    MediaChanged is MediaState: newest, |s| s.media.clone();
    AudioChanged is AudioState: newest, |s| s.audio.clone();
    BrightnessChanged is BrightnessState: newest, |s| s.brightness.clone();
    HardwareChanged is OsdHardwareState: every, |s| s.osd_hardware.clone();
    ThemeChanged is ThemeRoles: newest, |s| s.theme.clone();
}

/// The state of a stream as its callers get it: also an answer and a snapshot have this one.
pub(crate) fn published<W: Stated>(
    snapshot: &BarSnapshot,
    publication: &Publication,
    failed: Option<&str>,
) -> Published<W::Value> {
    let mut state = W::of(snapshot);
    if let Some(reason) = failed {
        state.failed(reason);
    }
    Published {
        publication: publication.clone(),
        state,
    }
}

fn write<W: Stated>(
    snapshot: &BarSnapshot,
    publication: &Publication,
    failed: Option<&str>,
) -> Result<Body, CannotWrite> {
    W::write_state(&published::<W>(snapshot, publication, failed))
}

type Told = Result<Arc<Body>, CannotWrite>;

enum Channel {
    Newest(watch::Sender<Option<Told>>),
    Every(broadcast::Sender<Told>),
}

impl Channel {
    fn newest() -> Self {
        Self::Newest(watch::Sender::new(None))
    }

    fn every() -> Self {
        Self::Every(broadcast::Sender::new(128))
    }
}

pub(super) struct Feed {
    write: fn(&BarSnapshot, &Publication, Option<&str>) -> Result<Body, CannotWrite>,
    channel: Channel,
}

impl Feed {
    #[cfg(test)]
    pub(super) const fn tells_every_step(&self) -> bool {
        matches!(self.channel, Channel::Every(_))
    }

    /// Call it while nobody else can read or change the snapshot.
    pub(super) fn tell(
        &self,
        snapshot: &BarSnapshot,
        publication: &Publication,
        failed: Option<&str>,
    ) {
        let write = || (self.write)(snapshot, publication, failed).map(Arc::new);
        match &self.channel {
            Channel::Newest(sender) if sender.receiver_count() > 0 => {
                sender.send_replace(Some(write()));
            }
            Channel::Every(sender) if sender.receiver_count() > 0 => {
                let _ = sender.send(write());
            }
            _ => {}
        }
    }

    /// What is told from now on. It has no end.
    pub(super) fn listen(&self) -> stream::BoxStream<'static, Change> {
        match &self.channel {
            Channel::Newest(sender) => {
                stream::unfold(sender.subscribe(), |mut states| async move {
                    states.changed().await.ok()?;
                    let told = states.borrow_and_update().clone()?;
                    Some((change(told), states))
                })
                .boxed()
            }
            Channel::Every(sender) => stream::unfold(sender.subscribe(), |mut states| async move {
                let change = match states.recv().await {
                    Ok(told) => change(told),
                    Err(RecvError::Lagged(count)) => Change::Lost(count),
                    Err(RecvError::Closed) => return None,
                };
                Some((change, states))
            })
            .boxed(),
        }
    }
}

/// A state that cannot be written ends the watch, and says so.
fn change(told: Told) -> Change {
    match told {
        Ok(body) => Change::Event(body),
        Err(error) => Change::Ended(ended(&Ended::Refused(Refused::Unknown(error.into())))),
    }
}
