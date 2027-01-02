//! What the display profiles need to know of the power: `power-daemon` knows it, and nothing of
//! its hardware or of its rules for the lid is done again here.
use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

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
    blocking_caller::HangUp,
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
}

pub(crate) async fn monitor(store: StateStore) {
    if !super::super::enabled() {
        return;
    }
    let socket = match crate::paths::socket::<PowerDaemon>() {
        Ok(socket) => socket,
        Err(error) => {
            tracing::error!(%error, "the display profiles cannot ask about the power");
            *store.display_context.write().await = Some(Context::default());
            return std::future::pending().await;
        }
    };
    let (facts, heard) = mpsc::channel(8);
    let _battery = Listening::to::<BatteryChanged>(socket.clone(), facts.clone(), |state| {
        Fact::battery(state.map(|it| &it.state))
    });
    let _lid = Listening::to::<SleepPolicyChanged>(socket, facts, |state| {
        Fact::lid(state.map(|it| &it.state))
    });
    learn(&store, heard).await;
}

/// A profile is chosen by both facts, so none is chosen before both were heard once: that one of
/// them is not known is something to hear too.
async fn learn(store: &StateStore, mut heard: mpsc::Receiver<Fact>) {
    let (mut plugged, mut lid_closed) = (None, None);
    while let Some(fact) = heard.recv().await {
        match fact {
            Fact::Plugged(now) => plugged = Some(now),
            Fact::LidClosed(now) => lid_closed = Some(now),
        }
        let (Some(plugged), Some(lid_closed)) = (plugged, lid_closed) else {
            continue;
        };
        let next = Some(Context {
            plugged,
            lid_closed,
        });
        let mut context = store.display_context.write().await;
        if *context != next {
            *context = next;
            store.display_changed.notify_one();
        }
    }
}

/// What a thread and its owner share.
#[derive(Default)]
struct Line {
    over: bool,
    connection: Option<HangUp>,
}

/// A thread that watches a stream whenever there is a daemon. It ends when this is dropped, also
/// while the daemon is silent or away.
struct Listening(Arc<(Mutex<Line>, Condvar)>);

impl Drop for Listening {
    fn drop(&mut self) {
        let (line, over) = &*self.0;
        let mut line = line.lock().unwrap();
        line.over = true;
        line.connection = None;
        over.notify_all();
    }
}

impl Listening {
    fn to<W: WatchOf<PowerDaemon, Part = (), Refused = Never>>(
        socket: PathBuf,
        facts: mpsc::Sender<Fact>,
        fact: fn(Option<&W::State>) -> Fact,
    ) -> Self {
        let line = Arc::<(Mutex<Line>, Condvar)>::default();
        let theirs = Arc::clone(&line);
        std::thread::spawn(move || listen::<W>(&socket, &theirs, &facts, fact));
        Self(line)
    }
}

fn listen<W: WatchOf<PowerDaemon, Part = (), Refused = Never>>(
    socket: &Path,
    (line, over): &(Mutex<Line>, Condvar),
    facts: &mpsc::Sender<Fact>,
    fact: fn(Option<&W::State>) -> Fact,
) {
    let connect = || -> anyhow::Result<_> {
        let daemon = BlockingCaller::connect(PowerDaemon, socket, PATIENCE)?;
        let hang_up = daemon.hang_up()?;
        Ok((daemon, hang_up))
    };
    loop {
        match connect() {
            Ok((mut daemon, hang_up)) => {
                {
                    let mut line = line.lock().unwrap();
                    if line.over {
                        return;
                    }
                    line.connection = Some(hang_up);
                }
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
        let line = line.lock().unwrap();
        let (line, _) = over
            .wait_timeout_while(line, PAUSE, |line| !line.over)
            .unwrap();
        if line.over {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use bar_api::{power::examples, published::Published};
    use shelllist_daemon_core::{
        api::{Daemon as _, Watch as _},
        socket::{Body, OPENING_BYTES, Outgoing},
    };
    use std::{
        io::{Read as _, Write as _},
        os::unix::net::{UnixListener, UnixStream},
        sync::Weak,
    };

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    fn battery_to(socket: PathBuf) -> (Listening, mpsc::Receiver<Fact>) {
        let (facts, heard) = mpsc::channel(8);
        let fact = |state: Option<&_>| Fact::battery(state.map(|it: &Published<_>| &it.state));
        (Listening::to::<BatteryChanged>(socket, facts, fact), heard)
    }

    /// The thread lets go of what it shares when it ends.
    async fn ended(line: Weak<(Mutex<Line>, Condvar)>) {
        let over = async {
            while line.strong_count() > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(LONG, over)
            .await
            .expect("the thread goes on");
    }

    #[tokio::test]
    async fn the_threads_end_with_their_monitor() {
        let folder = tempfile::tempdir().unwrap();
        // Nobody is there, and it waits before it tries again.
        let (listening, mut heard) = battery_to(folder.path().join("nobody.sock"));
        assert_eq!(heard.recv().await, Some(Fact::Plugged(None)));
        let line = Arc::downgrade(&listening.0);
        drop(listening);
        ended(line).await;

        // The daemon has told its state, and is silent now.
        let socket = folder.path().join("power.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (listening, mut heard) = battery_to(socket);
        let silent = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(&PowerDaemon::OPENING.encode()).unwrap();
            stream.read_exact(&mut [0; OPENING_BYTES]).unwrap();
            let state = Event::State(Published::example(examples::battery()));
            let body = Body::write(&state, BatteryChanged::MOST_EVENT).unwrap();
            let frame = Outgoing::event(1, body);
            stream.write_all(&frame.parts().concat()).unwrap();
            stream
        });
        let first = Fact::battery(Some(&examples::battery()));
        assert_eq!(heard.recv().await, Some(first));
        let _still_there: UnixStream = silent.await.unwrap();
        let line = Arc::downgrade(&listening.0);
        drop(listening);
        ended(line).await;
    }

    #[tokio::test]
    async fn nothing_is_known_before_both_facts_were_heard() {
        let store = StateStore::default();
        let (facts, heard) = mpsc::channel(1);
        let learning = tokio::spawn({
            let store = store.clone();
            async move { learn(&store, heard).await }
        });
        let changed = async || {
            let told = store.display_changed.notified();
            tokio::time::timeout(LONG, told).await.unwrap();
            store.display_context.read().await.clone()
        };
        for plugged in [Some(true), Some(false)] {
            facts.send(Fact::Plugged(plugged)).await.unwrap();
        }
        // The third is taken only when the second one was heard.
        let permit = facts.reserve().await.unwrap();
        assert_eq!(*store.display_context.read().await, None);
        permit.send(Fact::LidClosed(None));
        let known = |plugged, lid_closed| {
            Some(Context {
                plugged,
                lid_closed,
            })
        };
        assert_eq!(changed().await, known(Some(false), None));
        facts.send(Fact::LidClosed(Some(true))).await.unwrap();
        assert_eq!(changed().await, known(Some(false), Some(true)));
        facts.send(Fact::battery(None)).await.unwrap();
        assert_eq!(changed().await, known(None, Some(true)));
        drop(facts);
        learning.await.unwrap();
    }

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
        assert_eq!(Fact::battery(None), Fact::Plugged(None));
        assert_eq!(Fact::lid(None), Fact::LidClosed(None));
    }
}
