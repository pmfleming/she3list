//! A whole daemon that speaks frames, to copy from: the lamp and the safe of `sample-api`.
//!
//! What a daemon writes is the first half of this file. The listener does the rest, and the
//! blocking caller of the framework is the other side.
use std::{
    fs::DirBuilder,
    ops::ControlFlow,
    os::unix::fs::DirBuilderExt as _,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use sample_api::{
    SampleDaemon,
    lamp::{self, Lamp},
    safe::{self, Door, NotOpened},
};
use shelllist_daemon_core::{
    BlockingCaller, NoAnswer,
    api::{Daemon as _, Watch as _},
    socket::{Answer, Body, Ended, Event, Never, Refused, Secret},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, FrameListener, States, serve_connection};
use tokio::sync::{broadcast, oneshot};

// The daemon.

struct Sample {
    lamp: Mutex<Lamp>,
    /// Every event is encoded once, here, and goes to all who watch.
    changed: broadcast::Sender<Arc<Body>>,
}

impl lamp::Handler for Sample {
    type Caller = Asker;

    async fn get(&self, (): (), _: Asker) -> Answer<Lamp, Never> {
        Ok(self.lamp.lock().unwrap().clone())
    }

    async fn set(&self, to: Lamp, _: Asker) -> Answer<(), Never> {
        // Told under the lock, so that the events come in the order of the changes.
        let mut lamp = self.lamp.lock().unwrap();
        let event = lamp::Changed::write_state(&to);
        *lamp = to;
        if let Ok(event) = event {
            let _ = self.changed.send(Arc::new(event));
        }
        Ok(())
    }

    async fn changed(&self, (): (), _: Asker) -> Answer<States<lamp::Changed>, Never> {
        // First this, and then the state: nothing falls between the two.
        let events = self.changed.subscribe();
        let now = self.lamp.lock().unwrap().clone();
        States::following(&now, events)
    }
}

impl safe::Handler for Sample {
    type Caller = Asker;

    async fn open(&self, asked: safe::Opening, asker: Asker) -> Answer<(), NotOpened> {
        if asked.passphrase.reveal_secret() != "made up" {
            return Err(Refused::Said(NotOpened::Wrong { tries_left: 2 }));
        }
        // The answer goes out now, and after it the events of this drawer.
        asker.follow::<safe::Open>(&asked.drawer.unwrap_or_default());
        Ok(())
    }

    async fn turns(&self, drawer: u8, _: Asker) -> Answer<States<safe::Turns>, NotOpened> {
        if drawer > 3 {
            return Err(Refused::Said(NotOpened::Locked { seconds: None }));
        }
        // When what follows is at its end, what was watched has finished.
        let later = futures::stream::iter([Door::Open]);
        States::new(&Door::Turning { percent: 0 }, later)
    }
}

shelllist_daemon_tokio::serve_tables! {
    service: Sample;
    daemon: SampleDaemon;
    tables: [lamp, safe];
}

// And those who use it.

const LONG: Duration = Duration::from_secs(10);

fn off() -> Lamp {
    Lamp {
        on: false,
        percent: 0,
        seconds_left: None,
    }
}

fn use_it(socket: &Path) {
    let mut daemon = BlockingCaller::connect(SampleDaemon, socket, LONG).unwrap();
    assert_eq!(daemon.call::<lamp::Get>(&(), LONG), Ok(off()));
    let on = Lamp { on: true, ..off() };

    let mut other = BlockingCaller::connect(SampleDaemon, socket, LONG).unwrap();
    let mut seen = Vec::new();
    let end = daemon.watch::<lamp::Changed>(&(), LONG, |event| {
        let Event::State(state) = event else {
            panic!("{event:?}");
        };
        seen.push(state);
        match seen.len() {
            1 => {
                other.call::<lamp::Set>(&on, LONG).unwrap();
                ControlFlow::Continue(())
            }
            _ => ControlFlow::Break(()),
        }
    });
    assert_eq!((end, seen), (Ok(Ended::Stopped), vec![off(), on]));

    let opening = |passphrase: &str, drawer| safe::Opening {
        passphrase: Secret::new(passphrase.into()),
        drawer: Some(drawer),
    };
    let refused = daemon.call_then::<safe::Open>(&opening("else", 1), LONG);
    let wrong = NotOpened::Wrong { tries_left: 2 };
    assert_eq!(refused.err(), Some(NoAnswer::Refused(Refused::Said(wrong))));
    let ((), rest) = daemon
        .call_then::<safe::Open>(&opening("made up", 1), LONG)
        .unwrap();
    let mut doors = Vec::new();
    let end = rest.watch(|event| {
        doors.push(event);
        ControlFlow::Continue(())
    });
    assert_eq!(end, Ok(Ended::Finished));
    let turning = Door::Turning { percent: 0 };
    assert_eq!(doors, [turning, Door::Open].map(Event::State));

    // A watch can be refused like a call, before it has a state.
    let end = daemon.watch::<safe::Turns>(&4, LONG, |_| ControlFlow::Break(()));
    let locked = NotOpened::Locked { seconds: None };
    assert_eq!(end, Ok(Ended::Refused(Refused::Said(locked))));
}

#[tokio::test]
async fn a_daemon_made_from_a_declaration_is_called_and_watched() {
    let folder = Path::new("/tmp").join(format!("sample-daemon-{}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = FrameListener::bind(&folder, SampleDaemon::SOCKET)
        .await
        .unwrap();
    let socket = listener.path().to_owned();
    let service = Arc::new(Sample {
        lamp: Mutex::new(off()),
        changed: broadcast::channel(64).0,
    });
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(listener.serve(service, FrameLimits::default(), async {
        let _ = stopped.await;
    }));
    let used = tokio::task::spawn_blocking(move || use_it(&socket)).await;
    drop(stop);
    serving.await.unwrap().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    used.unwrap();
}

/// As a program is that somebody starts with a connection: no socket, and one caller.
#[tokio::test]
async fn one_connection_is_served_without_a_listener() {
    let serve = |stop: oneshot::Receiver<()>| {
        let service = Arc::new(Sample {
            lamp: Mutex::new(off()),
            changed: broadcast::channel(64).0,
        });
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        theirs.set_nonblocking(true).unwrap();
        let theirs = tokio::net::UnixStream::from_std(theirs).unwrap();
        let serving = serve_connection(theirs, service, FrameLimits::default(), async {
            let _ = stop.await;
        });
        (ours, tokio::spawn(serving))
    };

    // It is over when the caller has left.
    let (_stop, stopped) = oneshot::channel();
    let (ours, serving) = serve(stopped);
    let used = tokio::task::spawn_blocking(move || {
        let mut daemon = BlockingCaller::over(SampleDaemon, ours, LONG).unwrap();
        assert_eq!(daemon.call::<lamp::Get>(&(), LONG), Ok(off()));
    });
    used.await.unwrap();
    serving.await.unwrap().unwrap();

    // And when it is told to stop.
    let (stop, stopped) = oneshot::channel();
    let (ours, serving) = serve(stopped);
    let used = tokio::task::spawn_blocking(move || {
        let mut daemon = BlockingCaller::over(SampleDaemon, ours, LONG).unwrap();
        let mut stop = Some(stop);
        let end = daemon.watch::<lamp::Changed>(&(), LONG, |_| {
            drop(stop.take());
            ControlFlow::Continue(())
        });
        assert_eq!(end, Ok(Ended::Closing));
    });
    serving.await.unwrap().unwrap();
    used.await.unwrap();
}
