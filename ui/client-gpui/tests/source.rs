//! A panel on a daemon, made as the real ones are: the panel knows only its own `Ask`,
//! `News` and `Source`, and [`Real`] is the source that stands on the daemon's socket.
//! The daemon is played by the test, over a real socket in a temporary folder.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use app_api::events::{Data, Event};
use app_api::methods::Revision;
use app_api::replies::{self, Reply, Subscribed};
use app_api::{AppDaemon, ClientMessage, ClientRequest, stream};
use client::{Error, Options, Update};
use client_gpui::{Daemon, Line};
use gpui::{App, AppContext as _, Context, Entity, TestAppContext};
use serde_json::{Value, json};
use shelllist_daemon_core::{event_message, response_message};

// The panel. This part exists already for the real panels, with made-up sources.

/// What the panel is told.
enum News {
    Number(u64),
    /// Nobody knows how things are.
    Down,
    /// What became of the request with this number.
    Answer(u32, Became),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Became {
    Done,
    /// It was certainly not done.
    Refused,
    /// It may have been done.
    Unknown,
}

trait Source {
    /// Must not wait.
    fn ask(&mut self, number: u32);
}

struct Panel {
    source: Box<dyn Source>,
    number: Option<u64>,
    down: bool,
    answers: Vec<(u32, Became)>,
    told: usize,
}

impl Panel {
    fn hears(&mut self, news: News, cx: &mut Context<Self>) {
        self.told += 1;
        match news {
            News::Number(number) => (self.number, self.down) = (Some(number), false),
            News::Down => self.down = true,
            News::Answer(number, became) => self.answers.push((number, became)),
        }
        cx.notify();
    }
}

// The source on the daemon. This part is what a panel adds.

struct Real {
    line: Line<AppDaemon, News>,
}

const PATIENCE: Duration = Duration::from_secs(10);

impl Real {
    fn new(line: Line<AppDaemon, News>) -> Self {
        line.follow(&[stream::APPLICATIONS], Event::parse, |line, update| {
            match update {
                // What was known is out of date.
                Update::Began | Update::Missed(_) => read(line),
                // This daemon says that something has changed, and not what.
                Update::Event(event) => {
                    if let Data::Changed(change) = event.data {
                        return Some(News::Number(change.revision));
                    }
                }
                Update::Away(_) | Update::Refused(_) => return Some(News::Down),
            }
            None
        });
        Self { line }
    }
}

/// Reads the state. When the daemon goes meanwhile, the subscription says so.
fn read(line: &Line<AppDaemon, News>) {
    line.ask::<Revision>(&json!({}), PATIENCE, |it| it.ok().map(News::Number));
}

impl Source for Real {
    fn ask(&mut self, number: u32) {
        self.line.ask::<Revision>(&json!({}), PATIENCE, move |it| {
            let became = match it {
                Ok(_) => Became::Done,
                Err(Error::NotSent(_) | Error::Refused(_)) => Became::Refused,
                Err(Error::Unknown(_) | Error::Unreadable(_)) => Became::Unknown,
            };
            Some(News::Answer(number, became))
        });
    }
}

fn open(daemon: &Daemon<AppDaemon>, cx: &mut App) -> Entity<Panel> {
    cx.new(|cx| {
        let view = cx.weak_entity();
        let tell = move |news, cx: &mut App| {
            // The panel may have gone.
            let _ = view.update(cx, |view: &mut Panel, cx| view.hears(news, cx));
        };
        Panel {
            source: Box::new(Real::new(Line::new(daemon, tell, cx))),
            number: None,
            down: false,
            answers: Vec::new(),
            told: 0,
        }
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
    stream: Receiver<UnixStream>,
    requests: Receiver<ClientRequest>,
}

/// Serves the next connection on a thread of its own, because the client only runs when
/// the test lets it: every revision is `revision`, and `more` is said after the
/// subscription.
fn serve(listener: &UnixListener, revision: u64, more: String) -> Served {
    let listener = listener.try_clone().unwrap();
    let (stream_to, stream) = channel();
    let (requests_to, requests) = channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let _ = stream_to.send(stream.try_clone().unwrap());
        let mut writer = stream.try_clone().unwrap();
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            let message: ClientMessage = serde_json::from_str(&line).unwrap();
            let answer = match &message.request {
                ClientRequest::Call { id, .. } => {
                    Some((id, Reply::Revision { revision }, String::new()))
                }
                ClientRequest::Subscribe { id, .. } => {
                    let subscription = replies::Subscription { id: "one".into() };
                    let reply = Reply::Subscribed(Subscribed { subscription });
                    Some((id, reply, more.clone()))
                }
                _ => None,
            };
            if let Some((id, reply, more)) = answer {
                let reply = response_message(id, replies::success(reply));
                let _ = writer.write_all(format!("{reply}\n{more}").as_bytes());
            }
            let _ = requests_to.send(message.request);
        }
    });
    Served { stream, requests }
}

fn changed(revision: u64) -> Value {
    let event = Event::changed(stream::APPLICATIONS, "one", revision);
    event_message(stream::APPLICATIONS, event.into_value())
}

/// Runs what is ready until `done`. The socket is real and wakes the executor from
/// another thread, so there is no telling when.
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

fn start(place: &Place, cx: &mut TestAppContext) -> (Daemon<AppDaemon>, Entity<Panel>) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        let daemon = Daemon::start(Options::new(AppDaemon, &place.path), cx);
        let panel = open(&daemon, cx);
        (daemon, panel)
    })
}

#[gpui::test]
fn a_panel_follows_a_daemon_that_comes_and_goes(cx: &mut TestAppContext) {
    let place = Place::new();
    let (_daemon, panel) = start(&place, cx);
    run(cx, "down", |cx| panel.read_with(cx, |it, _| it.down));
    let ask = |cx: &mut TestAppContext, number| {
        panel.update(cx, |it, _| it.source.ask(number));
        run(cx, "an answer", |cx| {
            panel.read_with(cx, |it, _| {
                it.answers.last().is_some_and(|it| it.0 == number)
            })
        });
        panel.read_with(cx, |it, _| it.answers.last().unwrap().1)
    };
    assert_eq!(ask(cx, 1), Became::Refused);

    let listener = place.listen();
    let served = serve(&listener, 5, String::new());
    run(cx, "the state", |cx| {
        panel.read_with(cx, |it, _| it.number == Some(5) && !it.down)
    });
    assert_eq!(ask(cx, 2), Became::Done);
    let connection = served.stream.recv().unwrap();
    (&connection)
        .write_all(format!("{}\n", changed(6)).as_bytes())
        .unwrap();
    run(cx, "an event", |cx| {
        panel.read_with(cx, |it, _| it.number == Some(6))
    });

    connection.shutdown(std::net::Shutdown::Both).unwrap();
    run(cx, "down again", |cx| panel.read_with(cx, |it, _| it.down));
    // By itself, and with the state that the next daemon has.
    let _served = serve(&listener, 7, String::new());
    run(cx, "the new state", |cx| {
        panel.read_with(cx, |it, _| it.number == Some(7) && !it.down)
    });
}

#[gpui::test]
fn a_flood_leaves_time_for_others(cx: &mut TestAppContext) {
    const EVENTS: u64 = 20_000;
    let place = Place::new();
    let (_daemon, panel) = start(&place, cx);
    let listener = place.listen();
    let flood: String = (1..=EVENTS)
        .map(|it| format!("{}\n", changed(it)))
        .collect();
    let _served = serve(&listener, EVENTS, flood);
    // Without the clock, a panel gets one row and no more.
    let mut most = 0;
    run(cx, "the last event", |cx| {
        let before = panel.read_with(cx, |it, _| it.told);
        cx.run_until_parked();
        let row = panel.read_with(cx, |it, _| it.told) - before;
        most = most.max(row);
        panel.read_with(cx, |it, _| it.number == Some(EVENTS))
    });
    assert!(most <= 33, "{most} in a row");
    let told = panel.read_with(cx, |it, _| it.told);
    assert!((told as u64) < EVENTS / 2, "{told} of {EVENTS}");
}

#[gpui::test]
fn a_panel_that_goes_takes_its_line_along(cx: &mut TestAppContext) {
    let place = Place::new();
    let listener = place.listen();
    let served = serve(&listener, 1, String::new());
    let (_daemon, panel) = start(&place, cx);
    run(cx, "the state", |cx| {
        panel.read_with(cx, |it, _| it.number == Some(1))
    });
    cx.update(|_| drop(panel));
    run(cx, "the end of the subscription", |_| {
        let cancel =
            |it| matches!(it, ClientRequest::Cancel { request_id, .. } if request_id == "one");
        served.requests.try_iter().any(cancel)
    });
}
