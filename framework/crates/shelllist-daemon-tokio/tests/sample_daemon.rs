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
    api::{self, Daemon as _, Watch as _},
    socket::{Answer, Body, CannotWrite, Ended, Event, Never, NotDone, Opening, Refused, Secret},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, Change, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream,
    Watched,
};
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
}

/// What a daemon does with one table of its api.
macro_rules! of_table {
    ($table:ident) => {
        (
            |number| {
                let method = $table::Method::from_number(number)?;
                let then = method.then().map($table::Stream::number);
                Some(ServedMethod::new(method.name(), method.policy(), then))
            },
            |number| {
                let stream = $table::Stream::from_number(number)?;
                let (name, part) = (stream.name(), stream.most_part());
                Some(ServedStream { name, part })
            },
        )
    };
}
type Of<T> = fn(u16) -> Option<T>;
const TABLES: [(Of<ServedMethod>, Of<ServedStream>); 2] = [of_table!(lamp), of_table!(safe)];

fn turned_away(why: NotDone) -> Body {
    api::refusal(&Refused::NotDone(why))
}

/// An event that is too large ends the watch, and says so.
fn began(state: Result<Body, CannotWrite>) -> Result<Body, Body> {
    state.map_err(|error| api::ended(&Ended::Refused(Refused::Unknown(error.into()))))
}

impl FrameService for Sample {
    const OPENING: Opening = SampleDaemon::OPENING;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        TABLES.iter().find_map(|(of, _)| of(method))
    }

    fn stream(&self, stream: u16) -> Option<ServedStream> {
        TABLES.iter().find_map(|(_, of)| of(stream))
    }

    async fn call(&self, asker: Asker, method: u16, parameters: Body) -> Body {
        let answer = if let Some(method) = lamp::Method::from_number(method) {
            match lamp::Request::read(method, &parameters) {
                Ok(request) => request.answer(self, asker).await,
                Err(_) => return turned_away(NotDone::Unreadable),
            }
        } else if let Some(method) = safe::Method::from_number(method) {
            match safe::Request::read(method, &parameters) {
                Ok(request) => request.answer(self, asker).await,
                Err(_) => return turned_away(NotDone::Unreadable),
            }
        } else {
            return turned_away(NotDone::NotServed);
        };
        answer.unwrap_or_else(api::lost)
    }

    async fn watch(&self, _caller: &Caller, stream: u16, part: &Body) -> Result<Watched, Body> {
        let unreadable = || api::ended(&Ended::Refused(Refused::NotDone(NotDone::Unreadable)));
        if let Some(stream) = lamp::Stream::from_number(stream) {
            let lamp::Watched::Changed(()) =
                lamp::Watched::read(stream, part).map_err(|_| unreadable())?;
            // First this, and then the state: nothing falls between the two.
            let changes = self.changed.subscribe();
            let state = began(lamp::Changed::write_state(&self.lamp.lock().unwrap()))?;
            return Ok(Watched::following(state, changes));
        }
        if let Some(stream) = safe::Stream::from_number(stream) {
            let safe::Watched::Turns(drawer) =
                safe::Watched::read(stream, part).map_err(|_| unreadable())?;
            if drawer > 3 {
                return Err(api::ended(&Ended::Refused(Refused::NotDone(
                    NotDone::NotServed,
                ))));
            }
            let state = began(safe::Turns::write_state(&Door::Turning { percent: 0 }))?;
            let last = began(safe::Turns::write_state(&Door::Open))?;
            let changes = futures::stream::iter([Change::Event(Arc::new(last))]);
            // When the changes are at their end, what was watched has finished.
            return Ok(Watched::new(state, changes));
        }
        Err(api::ended(&Ended::Refused(Refused::NotDone(
            NotDone::NotServed,
        ))))
    }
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
