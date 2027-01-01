//! A panel on a daemon that speaks frames, made as the real ones are: the panel knows only
//! its own `News` and `Source`, and [`Real`] is the source that stands on the daemon's
//! socket. Here it is a small panel of applications, with the messages of the real daemon.
//! The daemon is played by the test, over a real socket in a temporary folder.

use std::io::{ErrorKind, Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use app_api::AppDaemon;
use app_api::applications::{Changed, Execute, Operation, Query, ResourcesChanged};
use app_api::examples;
use app_api::model::{ApplicationPage, OperationStatus};
use app_api::params::{ApplicationAction, ExecuteParams, QueryParams};
use app_api::refusals::NotBegun;
use client::api::{Call, Daemon as _, Watch};
use client::socket::{
    Arrived, Body, Ended, Fingerprint, FrameReader, FromCaller, OPENING_BYTES, Opening, Outgoing,
    Refused,
};
use client::{AskError, Limits, Update, Why};
use client_gpui::{FrameDaemon, FrameLine};
use gpui::{App, AppContext as _, Context, Entity, TestAppContext};

// The panel.

/// What the panel is told.
enum News {
    Page(Box<ApplicationPage>),
    /// The daemon is not there, and may still come.
    Away,
    /// The shell and the daemon are not the same build. Nothing that the panel can do helps.
    BadInstallation,
    /// What became of a launch, as far as is known.
    Launch(Launch),
    /// The usage was read again.
    Read(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Launch {
    /// The application is not as the panel shows it.
    Changed,
    /// It was certainly not begun, for another reason.
    NotBegun,
    /// It may have been begun.
    Unknown,
    Now(OperationStatus),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Nothing,
    Applications(usize),
    Away,
    BadInstallation,
}

trait Source {
    /// None of them may wait.
    fn launch(&mut self, target: &str);
    fn show_usage(&mut self, shown: bool);
}

struct Panel {
    source: Box<dyn Source>,
    shown: Shown,
    launches: Vec<Launch>,
    readings: Vec<u64>,
}

impl Panel {
    fn hears(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Page(page) => self.shown = Shown::Applications(page.applications.len()),
            News::Away => self.shown = Shown::Away,
            News::BadInstallation => self.shown = Shown::BadInstallation,
            News::Launch(launch) => self.launches.push(launch),
            News::Read(number) => self.readings.push(number),
        }
        cx.notify();
    }
}

// The source on the daemon. This part is what a panel adds.

const PATIENCE: Duration = Duration::from_secs(10);

struct Real {
    line: FrameLine<AppDaemon, News>,
    /// There is one while the usage is visible.
    usage: Option<FrameLine<AppDaemon, News>>,
}

impl Real {
    fn new(line: FrameLine<AppDaemon, News>) -> Self {
        line.watch::<Changed>(&(), |line, update| match update {
            // The state follows both, and the state of this stream says: ask again.
            Update::Began | Update::Missed(_) => None,
            Update::Event(_) => {
                let all = QueryParams::default();
                line.ask::<Query>(&all, PATIENCE, |it| it.ok().map(Box::new).map(News::Page));
                None
            }
            Update::Away(Why::Mismatch(_)) => Some(News::BadInstallation),
            Update::Away(_) | Update::Refused(_) => Some(News::Away),
        });
        Self { line, usage: None }
    }
}

impl Source for Real {
    fn launch(&mut self, target: &str) {
        let params = ExecuteParams::of(target, ApplicationAction::Launch);
        let answer = |it: Result<_, AskError<NotBegun>>| {
            Some(News::Launch(match it {
                Ok(_) => return None,
                Err(AskError::Refused(Refused::Said(NotBegun::Changed))) => Launch::Changed,
                Err(error) if error.nothing_happened() => Launch::NotBegun,
                Err(_) => Launch::Unknown,
            }))
        };
        self.line
            .ask_then::<Execute>(&params, PATIENCE, answer, |_, update| match update {
                Update::Event(now) => Some(News::Launch(Launch::Now(now.status))),
                Update::Began | Update::Missed(_) => None,
                Update::Away(_) | Update::Refused(_) => Some(News::Launch(Launch::Unknown)),
            });
    }

    fn show_usage(&mut self, shown: bool) {
        self.usage = shown.then(|| {
            let line = self.line.another();
            line.watch::<ResourcesChanged>(&(), |_, update| match update {
                Update::Event(number) => Some(News::Read(number)),
                _ => None,
            });
            line
        });
    }
}

fn open(place: &Place, cx: &mut TestAppContext) -> (FrameDaemon<AppDaemon>, Entity<Panel>) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        let limits = Limits {
            longest_pause: 200,
            ..Limits::default()
        };
        let daemon = FrameDaemon::start(AppDaemon, &place.path, limits, cx);
        let panel = cx.new(|cx| {
            let view = cx.weak_entity();
            let tell = move |news, cx: &mut App| {
                // The panel may have gone.
                let _ = view.update(cx, |view: &mut Panel, cx| view.hears(news, cx));
            };
            Panel {
                source: Box::new(Real::new(FrameLine::new(&daemon, tell, cx))),
                shown: Shown::Nothing,
                launches: Vec::new(),
                readings: Vec::new(),
            }
        });
        (daemon, panel)
    })
}

// The daemon that the test plays.

struct Place {
    _folder: tempfile::TempDir,
    path: PathBuf,
}

impl Place {
    fn new() -> Self {
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let folder = tempfile::tempdir_in("/tmp").unwrap();
        let path = folder.path().join("fake.sock");
        Self {
            _folder: folder,
            path,
        }
    }

    fn listen(&self) -> UnixListener {
        let _ = std::fs::remove_file(&self.path);
        UnixListener::bind(&self.path).unwrap()
    }
}

/// What the daemon's side of one connection sees.
struct Served {
    stream: UnixStream,
    frames: Receiver<FromCaller>,
}

impl Served {
    fn event<W: Watch>(&self, number: u64, state: &W::State) {
        let event = Outgoing::event(number, W::write_state(state).unwrap());
        (&self.stream).write_all(&event.parts().concat()).unwrap();
    }

    fn ended(&self, number: u64) {
        let ended = Outgoing::ended(number, client::api::ended(&Ended::Finished));
        (&self.stream).write_all(&ended.parts().concat()).unwrap();
    }
}

fn page(rows: usize) -> ApplicationPage {
    ApplicationPage {
        applications: (0..rows)
            .flat_map(|_| examples::page().applications)
            .collect(),
        ..examples::page()
    }
}

/// What the daemon answers to one frame, at once.
fn answers(frame: &FromCaller, body: &Body, rows: usize) -> Option<Outgoing> {
    match *frame {
        FromCaller::Watch { number, stream } => {
            let state = match stream {
                Changed::NUMBER => Changed::write_state(&1),
                ResourcesChanged::NUMBER => ResourcesChanged::write_state(&7),
                other => panic!("{other}"),
            };
            Some(Outgoing::event(number, state.unwrap()))
        }
        FromCaller::Call { number, method } => {
            let answer = match method {
                Query::NUMBER => Query::write_answer(&Ok(page(rows))),
                Execute::NUMBER => {
                    let asked = Execute::read_params(body).unwrap();
                    assert_eq!(asked.action, ApplicationAction::Launch);
                    Execute::write_answer(&match asked.target_id.as_str() {
                        "editor" => Ok(examples::operation(OperationStatus::Accepted)),
                        _ => Err(Refused::Said(NotBegun::Changed)),
                    })
                }
                other => panic!("{other}"),
            };
            Some(Outgoing::answer(number, answer.unwrap()))
        }
        FromCaller::Stop { .. } => None,
    }
}

/// Serves the next connection on a thread of its own, because the client only runs when the
/// test lets it.
fn serve(listener: &UnixListener, rows: usize) -> Receiver<Served> {
    let listener = listener.try_clone().unwrap();
    let (to, served) = channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut theirs = [0; OPENING_BYTES];
        stream.read_exact(&mut theirs).unwrap();
        AppDaemon::OPENING.check(&theirs).unwrap();
        stream.write_all(&AppDaemon::OPENING.encode()).unwrap();
        let (frames_to, frames) = channel();
        let _ = to.send(Served {
            stream: stream.try_clone().unwrap(),
            frames,
        });
        let mut reader = FrameReader::<FromCaller>::new();
        let mut part = [0; 4096];
        loop {
            let count = match stream.read(&mut part) {
                Ok(0) => return,
                Err(error) if error.kind() == ErrorKind::ConnectionReset => return,
                count => count.unwrap(),
            };
            let mut bytes = &part[..count];
            while let Some(arrived) = reader.feed(&mut bytes, |_| Some(u32::MAX)).unwrap() {
                let Arrived::Frame { header, body } = arrived else {
                    panic!("{arrived:?}");
                };
                if let Some(answer) = answers(&header, &body, rows) {
                    let _ = stream.write_all(&answer.parts().concat());
                }
                let _ = frames_to.send(header);
            }
        }
    });
    served
}

/// Runs what is ready until `done`. The socket is real and wakes the executor from another
/// thread, so there is no telling when.
fn run(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..2_000 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("waited in vain: {what}");
}

fn shows(cx: &mut TestAppContext, panel: &Entity<Panel>, shown: Shown) {
    run(cx, &format!("{shown:?}"), |cx| {
        panel.read_with(cx, |it, _| it.shown == shown)
    });
}

/// Waits for a frame, and gives what `wanted` makes of it.
fn frame<T>(
    cx: &mut TestAppContext,
    served: &Served,
    wanted: impl Fn(FromCaller) -> Option<T>,
) -> T {
    let mut found = None;
    run(cx, "a frame", |_| {
        found = served.frames.try_iter().find_map(&wanted);
        found.is_some()
    });
    found.unwrap()
}

#[gpui::test]
fn a_panel_follows_a_daemon_and_tells_a_missing_one_from_a_wrong_one(cx: &mut TestAppContext) {
    let place = Place::new();
    let (_daemon, panel) = open(&place, cx);
    shows(cx, &panel, Shown::Away);
    panel.update(cx, |it, _| it.source.launch("editor"));
    run(cx, "the launch is not begun", |cx| {
        panel.read_with(cx, |it, _| it.launches == [Launch::NotBegun])
    });

    let listener = place.listen();
    let served = serve(&listener, 2);
    shows(cx, &panel, Shown::Applications(2));
    let connection = served.recv().unwrap();
    connection.stream.shutdown(Shutdown::Both).unwrap();
    drop(listener);
    shows(cx, &panel, Shown::Away);

    // Another build of the same daemon.
    let listener = place.listen();
    let other = Opening {
        fingerprint: Fingerprint::from_bytes([1; 32]),
        ..AppDaemon::OPENING
    };
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(&other.encode()).unwrap();
        // Held open: it has not gone, it is the wrong one.
        let _ = stream.read_to_end(&mut Vec::new());
        std::thread::park();
        drop(listener);
    });
    shows(cx, &panel, Shown::BadInstallation);

    // By itself, when the right one is there.
    let _served = serve(&place.listen(), 3);
    shows(cx, &panel, Shown::Applications(3));
}

#[gpui::test]
fn what_follows_an_answer_reaches_the_panel_to_its_end(cx: &mut TestAppContext) {
    let place = Place::new();
    let served = serve(&place.listen(), 1);
    let (_daemon, panel) = open(&place, cx);
    shows(cx, &panel, Shown::Applications(1));
    let served = served.recv().unwrap();

    panel.update(cx, |it, _| it.source.launch("other"));
    run(cx, "a refusal", |cx| {
        panel.read_with(cx, |it, _| it.launches == [Launch::Changed])
    });

    panel.update(cx, |it, _| it.source.launch("editor"));
    // The second of the two.
    let execute = |it| match it {
        FromCaller::Call { number, method } if method == Execute::NUMBER => Some(number),
        _ => None,
    };
    let mut number = 0;
    for _ in 0..2 {
        number = frame(cx, &served, execute);
    }
    for status in [OperationStatus::Running, OperationStatus::Completed] {
        served.event::<Operation>(number, &examples::operation(status));
    }
    served.ended(number);
    run(cx, "the end", |cx| {
        panel.read_with(cx, |it, _| it.launches.len() == 3)
    });
    panel.read_with(cx, |it, _| {
        let now = [OperationStatus::Running, OperationStatus::Completed].map(Launch::Now);
        assert_eq!(it.launches[1..], now);
    });
}

/// The app daemon reads every two seconds for as long as somebody watches the usage.
#[gpui::test]
fn what_is_watched_while_it_is_visible_ends_with_its_line(cx: &mut TestAppContext) {
    let place = Place::new();
    let served = serve(&place.listen(), 1);
    let (_daemon, panel) = open(&place, cx);
    shows(cx, &panel, Shown::Applications(1));
    let served = served.recv().unwrap();
    assert!(!served.frames.try_iter().any(
        |it| matches!(it, FromCaller::Watch { stream, .. } if stream == ResourcesChanged::NUMBER)
    ));

    panel.update(cx, |it, _| it.source.show_usage(true));
    let usage = frame(cx, &served, |it| match it {
        FromCaller::Watch { number, stream } if stream == ResourcesChanged::NUMBER => Some(number),
        _ => None,
    });
    served.event::<ResourcesChanged>(usage, &8);
    run(cx, "two readings", |cx| {
        panel.read_with(cx, |it, _| it.readings == [7, 8])
    });

    panel.update(cx, |it, _| it.source.show_usage(false));
    let stopped = frame(cx, &served, |it| match it {
        FromCaller::Stop { number } => Some(number),
        _ => None,
    });
    assert_eq!(stopped, usage);
    // The rest of the panel goes on.
    panel.update(cx, |it, _| it.source.launch("other"));
    run(cx, "a refusal", |cx| {
        panel.read_with(cx, |it, _| it.launches == [Launch::Changed])
    });
}
