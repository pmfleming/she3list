//! What the display profiles need to know of the power: `power-daemon` knows it, and nothing of
//! its hardware or of its rules for the lid is done again here.
use std::{ops::ControlFlow, path::PathBuf, time::Duration};

use bar_api::{
    PowerDaemon,
    power::{
        battery::{BatteryChanged, BatteryState},
        sleep::{SleepPolicyChanged, SleepPolicyState},
    },
};
use shelllist_daemon_core::{
    BlockingCaller,
    api::WatchOf,
    socket::{Event, Never},
};
use tokio::sync::mpsc;

use super::Context;
use crate::state::StateStore;

const PATIENCE: Duration = Duration::from_secs(5);
/// Before the daemon is looked for again.
const PAUSE: Duration = Duration::from_secs(3);

/// `None` is what is not known: also while there is no daemon to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fact {
    Plugged(Option<bool>),
    LidClosed(Option<bool>),
}

impl Fact {
    fn battery(state: Option<&BatteryState>) -> Self {
        let known = state.filter(|it| it.available && it.power_available);
        Self::Plugged(known.map(|it| it.plugged))
    }

    fn lid(state: Option<&SleepPolicyState>) -> Self {
        let known = state.filter(|it| it.lid.available);
        Self::LidClosed(known.and_then(|it| it.lid.closed))
    }

    fn tell(self, context: &mut Context) {
        match self {
            Self::Plugged(plugged) => context.plugged = plugged,
            Self::LidClosed(closed) => context.lid_closed = closed,
        }
    }
}

pub(crate) async fn monitor(store: StateStore) {
    if !super::super::enabled() {
        return;
    }
    let socket = match crate::paths::socket::<PowerDaemon>() {
        Ok(socket) => socket,
        Err(error) => {
            tracing::error!(%error, "the display profiles cannot ask about the power");
            return std::future::pending().await;
        }
    };
    let (facts, mut heard) = mpsc::channel(8);
    listen::<BatteryChanged>(socket.clone(), facts.clone(), |state| {
        Fact::battery(state.map(|it| &it.state))
    });
    listen::<SleepPolicyChanged>(socket, facts, |state| Fact::lid(state.map(|it| &it.state)));
    while let Some(fact) = heard.recv().await {
        let mut context = store.display_context.write().await;
        let mut next = context.clone();
        fact.tell(&mut next);
        if *context != next {
            *context = next;
            store.display_changed.notify_one();
        }
    }
}

/// A thread that watches `W` whenever there is a daemon, until nobody hears the facts.
fn listen<W: WatchOf<PowerDaemon, Part = (), Refused = Never>>(
    socket: PathBuf,
    facts: mpsc::Sender<Fact>,
    fact: fn(Option<&W::State>) -> Fact,
) {
    std::thread::spawn(move || {
        loop {
            match BlockingCaller::connect(PowerDaemon, &socket, PATIENCE) {
                Ok(mut daemon) => {
                    let end = daemon.watch::<W>(&(), PATIENCE, |event| {
                        // After `Missed` the whole state comes again.
                        let Event::State(state) = event else {
                            return ControlFlow::Continue(());
                        };
                        match facts.blocking_send(fact(Some(&state))) {
                            Ok(()) => ControlFlow::Continue(()),
                            Err(_) => ControlFlow::Break(()),
                        }
                    });
                    tracing::debug!(stream = W::NAME, ?end, "power-daemon tells no more");
                }
                Err(error) => tracing::debug!(stream = W::NAME, %error, "no power-daemon"),
            }
            if facts.blocking_send(fact(None)).is_err() {
                return;
            }
            std::thread::sleep(PAUSE);
        }
    });
}

#[cfg(test)]
mod tests {
    use bar_api::power::examples;

    use super::*;

    #[test]
    fn unavailable_power_never_becomes_a_false_battery_or_open_lid_match() {
        let battery = BatteryState {
            plugged: false,
            ..examples::battery()
        };
        assert_eq!(Fact::battery(Some(&battery)), Fact::Plugged(Some(false)));
        for unknown in [
            BatteryState {
                available: false,
                ..battery.clone()
            },
            BatteryState {
                power_available: false,
                ..battery
            },
        ] {
            assert_eq!(Fact::battery(Some(&unknown)), Fact::Plugged(None));
        }
        let mut policy = examples::sleep_policy();
        policy.lid.closed = Some(false);
        policy.lid.available = true;
        assert_eq!(Fact::lid(Some(&policy)), Fact::LidClosed(Some(false)));
        policy.lid.available = false;
        assert_eq!(Fact::lid(Some(&policy)), Fact::LidClosed(None));

        let mut context = Context {
            plugged: Some(false),
            lid_closed: Some(false),
        };
        Fact::battery(None).tell(&mut context);
        Fact::lid(None).tell(&mut context);
        assert_eq!(context, Context::default());
    }
}
