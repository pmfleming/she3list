//! The client against a daemon that the test plays itself, over a real socket in a
//! temporary folder and in the real format: the lines are made by the functions that
//! the daemons make them with.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use app_api::events::{Data, Event, SubscribedData};
use app_api::methods::{Revision, UpdateSettings};
use app_api::params::UpdateSettingsParams;
use app_api::replies::{self, ErrorCode, Reply, Subscribed};
use app_api::{API, AppDaemon, ClientMessage, ClientRequest, stream};
use client::{Asked, Client, Error, Limits, NotSent, Options, Presence, Unknown, Update, Why};
use futures_lite::future::{block_on, or};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    ApiIdentity, event_message, protocol_error_message, response_error_message, response_message,
    success, transport_error_message,
};

const LONG: Duration = Duration::from_secs(10);
const SOON: Duration = Duration::from_millis(100);

/// The place where a daemon may listen.
struct Place {
    folder: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let folder = tempfile::Builder::new().prefix("cl-").tempdir_in("/tmp");
        Self {
            folder: folder.unwrap(),
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.path().join("fake.sock")
    }

    fn listen(&self) -> UnixListener {
        let _ = std::fs::remove_file(self.path());
        UnixListener::bind(self.path()).unwrap()
    }

    fn client(&self) -> Client<AppDaemon> {
        self.client_with(Limits::default())
    }

    fn client_with(&self, limits: Limits) -> Client<AppDaemon> {
        start(&self.path(), limits)
    }
}

fn start(path: &Path, limits: Limits) -> Client<AppDaemon> {
    let (client, work) = Client::new(Options::new(AppDaemon, path).limits(limits));
    std::thread::spawn(move || block_on(work));
    client
}

/// The daemon's side of one connection.
struct Peer {
    reader: BufReader<UnixStream>,
}

impl Peer {
    fn accept(listener: &UnixListener) -> Self {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        stream.set_write_timeout(Some(LONG)).unwrap();
        Self {
            reader: BufReader::new(stream),
        }
    }

    fn read(&mut self) -> ClientRequest {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        let message: ClientMessage = serde_json::from_str(&line).unwrap();
        message.validate().unwrap();
        message.request
    }

    fn read_call(&mut self) -> String {
        match self.read() {
            ClientRequest::Call { id, .. } => id,
            other => panic!("{other:?}"),
        }
    }

    /// Nothing comes for a while.
    fn is_quiet(&mut self) -> bool {
        self.reader.get_ref().set_read_timeout(Some(SOON)).unwrap();
        let quiet = self.reader.fill_buf().is_err();
        self.reader.get_ref().set_read_timeout(Some(LONG)).unwrap();
        quiet
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.reader.get_mut().write_all(bytes).unwrap();
    }

    fn say(&mut self, message: &Value) {
        self.raw(format!("{message}\n").as_bytes());
    }

    fn reply(&mut self, id: &str, reply: Reply) {
        self.say(&response_message(id, replies::success(reply)));
    }

    fn revision(&mut self, id: &str, revision: u64) {
        self.reply(id, Reply::Revision { revision });
    }

    /// Takes a subscription and gives it a name.
    fn subscribe(&mut self, name: &str) -> Vec<String> {
        let ClientRequest::Subscribe { id, streams } = self.read() else {
            panic!("not a subscription");
        };
        let subscription = replies::Subscription { id: name.into() };
        self.reply(&id, Reply::Subscribed(Subscribed { subscription }));
        streams
    }

    fn event(&mut self, event: Event<'_>) {
        let stream = event.stream.to_string();
        self.say(&event_message(&stream, event.into_value()));
    }

    fn changed(&mut self, name: &str, revision: u64) {
        self.event(Event::changed(stream::APPLICATIONS, name, revision));
    }
}

/// Fails the test instead of waiting for ever.
fn wait<T>(work: impl Future<Output = T>) -> T {
    block_on(or(async { Some(work.await) }, async {
        async_io::Timer::after(LONG).await;
        None
    }))
    .expect("nothing came")
}

fn ask(client: &Client<AppDaemon>) -> Asked<u64> {
    client.call::<Revision>(&json!({}), LONG)
}

fn changes(client: &Client<AppDaemon>) -> client::Subscription<Event<'static>> {
    client.subscribe(&[stream::APPLICATIONS], Event::parse)
}

fn revision_of(update: Option<Update<Event<'static>>>) -> u64 {
    match update {
        Some(Update::Event(event)) => match event.data {
            Data::Changed(data) => data.revision,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn becomes(client: &Client<AppDaemon>, wanted: &Presence) {
    let mut presences = client.presences();
    wait(async { while presences.next().await.as_ref() != Some(wanted) {} });
}

#[test]
fn answers_find_their_questions_in_any_order() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let asked: Vec<_> = (0..8).map(|_| ask(&client)).collect();
    let mut peer = Peer::accept(&listener);
    let mut ids: Vec<_> = (0..8).map(|number| (peer.read_call(), number)).collect();
    ids.reverse();
    ids.swap(1, 5);
    for (id, number) in ids {
        peer.revision(&id, number);
        // Nobody asked for these.
        peer.revision(&id, 99);
        peer.revision("call-12345", 99);
        peer.revision("somebody-else", 99);
    }
    for (number, asked) in asked.into_iter().enumerate() {
        assert_eq!(wait(asked), Ok(number as u64));
    }
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn refusals_are_typed_and_say_what_became_of_the_request() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    let mut answer = |make: &dyn Fn(&str) -> Value| {
        let asked = ask(&client);
        let id = peer.read_call();
        peer.say(&make(&id));
        wait(asked).unwrap_err()
    };

    let error =
        answer(&|id| response_message(id, replies::error(ErrorCode::StaleState, "it has changed")));
    let Error::Refused(error) = error else {
        panic!("{error:?}");
    };
    assert_eq!(ErrorCode::parse(&error.code), Some(ErrorCode::StaleState));

    // The socket answers instead of the daemon.
    let error = answer(&|id| {
        let mut line = response_error_message(id, "full");
        line["outcome"] = "rejected-before-dispatch".into();
        line
    });
    assert_eq!(error, Error::NotSent(NotSent::Rejected("full".into())));
    let error = answer(&|id| {
        let mut line = response_error_message(id, "too slow");
        line["outcome"] = "outcome-unknown".into();
        line
    });
    assert_eq!(error, Error::Unknown(Unknown::Reported("too slow".into())));

    // An answer of another type concerns only who asked.
    let error = answer(&|id| response_message(id, success(API, json!({"revision": "many"}))));
    assert!(matches!(error, Error::Unreadable(_)), "{error:?}");
    let error = answer(&|id| response_message(id, json!({"new": "envelope"})));
    assert!(matches!(error, Error::Unreadable(_)), "{error:?}");
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn without_a_daemon_requests_fail_at_once_and_it_is_found_when_it_comes() {
    let place = Place::new();
    let client = place.client();
    // This one may still wait for the first attempt.
    let away = Error::NotSent(NotSent::Away(Why::NotRunning));
    assert_eq!(wait(ask(&client)), Err(away.clone()));
    let begun = Instant::now();
    assert_eq!(wait(ask(&client)), Err(away.clone()));
    assert!(begun.elapsed() < SOON);
    let mut changes = changes(&client);
    assert_eq!(wait(changes.next()), Some(Update::Away(Why::NotRunning)));

    // What a crash leaves: the file is there and nobody listens.
    drop(place.listen());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(wait(ask(&client)), Err(away));

    let listener = place.listen();
    client.hurry();
    let mut peer = Peer::accept(&listener);
    assert_eq!(peer.subscribe("one"), [stream::APPLICATIONS]);
    assert_eq!(wait(changes.next()), Some(Update::Began));
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn a_daemon_that_goes_in_the_middle_leaves_nobody_waiting() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        in_flight: 1,
        ..Limits::default()
    });
    let mut changes = changes(&client);
    let mut peer = Peer::accept(&listener);
    peer.subscribe("one");
    let (sent, waiting) = (ask(&client), ask(&client));
    peer.read_call();
    peer.changed("one", 1);
    drop(peer);
    assert_eq!(wait(sent), Err(Error::Unknown(Unknown::Lost(Why::Closed))));
    assert_eq!(
        wait(waiting),
        Err(Error::NotSent(NotSent::Away(Why::Closed)))
    );

    // It comes back by itself. The old name of the subscription means nothing now.
    let mut peer = Peer::accept(&listener);
    assert_eq!(peer.subscribe("two"), [stream::APPLICATIONS]);
    peer.changed("one", 98);
    peer.changed("two", 2);
    let mut told = Vec::new();
    while told.last() != Some(&Some(2)) {
        told.push(match wait(changes.next()).unwrap() {
            Update::Event(event) => Some(revision_of(Some(Update::Event(event)))),
            Update::Began => None,
            Update::Away(why) => {
                assert_eq!(why, Why::Closed);
                continue;
            }
            other => panic!("{other:?}"),
        });
    }
    // The first part may be gone: `Began` makes it out of date.
    assert!(told.ends_with(&[None, Some(2)]), "{told:?}");
    let asked = ask(&client);
    let id = peer.read_call();
    peer.revision(&id, 7);
    assert_eq!(wait(asked), Ok(7));
}

#[test]
fn a_slow_answer_is_given_up_at_the_deadline_and_ignored_when_it_comes() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        in_flight: 1,
        ..Limits::default()
    });
    let mut peer = Peer::accept(&listener);
    let begun = Instant::now();
    let slow = client.call::<Revision>(&json!({}), SOON * 2);
    let late = peer.read_call();
    let behind = client.call::<Revision>(&json!({}), SOON);
    assert_eq!(wait(behind), Err(Error::NotSent(NotSent::TimedOut)));
    assert_eq!(wait(slow), Err(Error::Unknown(Unknown::TimedOut)));
    assert!((SOON * 2..SOON * 10).contains(&begun.elapsed()));

    // The daemon still works on it, so the next one waits for its place.
    let next = ask(&client);
    assert!(peer.is_quiet());
    peer.revision(&late, 1);
    let id = peer.read_call();
    peer.revision(&id, 2);
    assert_eq!(wait(next), Ok(2));
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn a_dropped_request_is_not_sent_or_its_answer_is_ignored() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        in_flight: 1,
        ..Limits::default()
    });
    let mut peer = Peer::accept(&listener);
    let sent = ask(&client);
    let first = peer.read_call();
    let waiting = ask(&client);
    let wanted = ask(&client);
    drop(waiting);
    drop(sent);
    peer.revision(&first, 1);
    let id = peer.read_call();
    peer.revision(&id, 3);
    assert_eq!(wait(wanted), Ok(3));
    assert!(peer.is_quiet(), "the dropped one was sent");
}

/// Each of these lines makes everything after it doubtful.
#[test]
fn a_line_that_is_no_message_ends_the_connection() {
    let bad: [(&str, Vec<u8>); 7] = [
        ("not JSON", b"hello\n".to_vec()),
        ("no kind", b"{\"id\":\"call-1\"}\n".to_vec()),
        ("cut", b"{\"kind\":\"response\",\"id\":\"ca\n".to_vec()),
        ("not text", b"\xff\xfe\n".to_vec()),
        ("too long", vec![b'x'; 5_000]),
        (
            "said by the socket",
            format!("{}\n", transport_error_message("gone")).into_bytes(),
        ),
        (
            "a request it could not read",
            format!("{}\n", protocol_error_message("what?")).into_bytes(),
        ),
    ];
    for (name, bytes) in bad {
        let place = Place::new();
        let listener = place.listen();
        let client = place.client_with(Limits {
            line_bytes: 4_000,
            ..Limits::default()
        });
        let asked = ask(&client);
        let mut peer = Peer::accept(&listener);
        peer.read_call();
        // Empty lines and kinds of a newer daemon are no reason.
        peer.raw(b"\n\r\n{\"kind\":\"greeting\"}\n");
        peer.raw(&bytes);
        let error = wait(asked).unwrap_err();
        assert!(
            matches!(error, Error::Unknown(Unknown::Lost(Why::Broken(_)))),
            "{name}: {error:?}"
        );
        let mut peer = Peer::accept(&listener);
        let asked = ask(&client);
        let id = peer.read_call();
        peer.revision(&id, 1);
        assert_eq!(wait(asked), Ok(1), "{name}");
    }
}

#[test]
fn another_version_is_told_and_waited_out() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut changes = changes(&client);
    let mut peer = Peer::accept(&listener);
    let ClientRequest::Subscribe { id, .. } = peer.read() else {
        panic!();
    };
    let asked = ask(&client);
    peer.read_call();
    let newer = ApiIdentity::new(API.protocol, API.version + 1);
    peer.say(&response_message(
        &id,
        success(newer, json!({"subscription": {"id": "one"}})),
    ));
    let why = Why::OtherApi {
        protocol: API.protocol.into(),
        version: API.version + 1,
    };
    assert_eq!(wait(asked), Err(Error::Unknown(Unknown::Lost(why.clone()))));
    assert_eq!(wait(changes.next()), Some(Update::Away(why.clone())));
    assert_eq!(client.presence(), Presence::Away(why.clone()));
    assert_eq!(wait(ask(&client)), Err(Error::NotSent(NotSent::Away(why))));
    // It does not ask that daemon again and again.
    assert!(peer.is_quiet());
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
    listener.set_nonblocking(false).unwrap();

    // The right one is started.
    drop(peer);
    let mut peer = Peer::accept(&listener);
    peer.subscribe("one");
    while wait(changes.next()) != Some(Update::Began) {}
    assert_eq!(client.presence(), Presence::Here);
}

#[test]
fn a_flood_is_cut_short_and_said_so() {
    const EVENTS: u64 = 50_000;
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut changes = changes(&client);
    let mut peer = Peer::accept(&listener);
    peer.subscribe("one");
    peer.event(Event::subscribed(
        stream::APPLICATIONS,
        "one",
        SubscribedData {
            catalog_revision: 1,
            window_revision: 1,
            settings_revision: 1,
            runtime_revision: 1,
        },
    ));
    let mut lines = String::new();
    for revision in 1..=EVENTS {
        let event = Event::changed(stream::APPLICATIONS, "one", revision).into_value();
        lines += &format!("{}\n", event_message(stream::APPLICATIONS, event));
    }
    // Nobody reads the events, and the daemon can write all the same. Answers come
    // through too.
    let asked = ask(&client);
    let id = peer.read_call();
    peer.raw(lines.as_bytes());
    peer.revision(&id, 5);
    assert_eq!(wait(asked), Ok(5));

    assert_eq!(wait(changes.next()), Some(Update::Began));
    let Some(Update::Missed(lost)) = wait(changes.next()) else {
        panic!("it was not told");
    };
    let mut kept = 0;
    let mut last = 0;
    while last != EVENTS {
        let revision = revision_of(wait(changes.next()));
        assert!(revision > last);
        last = revision;
        kept += 1;
    }
    assert!(kept <= Limits::default().events as u64);
    assert_eq!(lost + kept, EVENTS + 1, "every event is counted");
}

#[test]
fn an_event_that_cannot_be_read_is_a_missed_one() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut changes = changes(&client);
    let mut peer = Peer::accept(&listener);
    peer.subscribe("one");
    let mut event = Event::changed(stream::APPLICATIONS, "one", 1).into_value();
    event["data"] = json!({"revision": "many"});
    peer.say(&event_message(stream::APPLICATIONS, event));
    peer.say(&event_message(stream::APPLICATIONS, json!({"new": true})));
    // Of a newer daemon: passed over.
    let mut event = Event::changed(stream::APPLICATIONS, "one", 1).into_value();
    event["event"] = "renamed".into();
    peer.say(&event_message(stream::APPLICATIONS, event));
    peer.changed("one", 4);
    assert_eq!(wait(changes.next()), Some(Update::Began));
    let mut missed = 0;
    let after = loop {
        match wait(changes.next()) {
            Some(Update::Missed(count)) => missed += count,
            other => break revision_of(other),
        }
    };
    assert_eq!((missed, after), (2, 4));
}

#[test]
fn subscriptions_are_apart_and_end_when_dropped() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut first = changes(&client);
    let mut peer = Peer::accept(&listener);
    peer.subscribe("one");
    let mut second = changes(&client);
    peer.subscribe("two");
    peer.changed("two", 2);
    peer.changed("one", 1);
    for (changes, revision) in [(&mut first, 1), (&mut second, 2)] {
        assert_eq!(wait(changes.next()), Some(Update::Began));
        assert_eq!(revision_of(wait(changes.next())), revision);
    }
    drop(first);
    let ClientRequest::Cancel { request_id, .. } = peer.read() else {
        panic!("not cancelled");
    };
    assert_eq!(request_id, "one");
}

#[test]
fn a_refused_subscription_is_told_and_tried_again() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut changes = changes(&client);
    let mut peer = Peer::accept(&listener);
    let ClientRequest::Subscribe { id, .. } = peer.read() else {
        panic!();
    };
    let refusal = replies::error(ErrorCode::SubscriptionUnavailable, "too many");
    peer.say(&response_message(&id, refusal));
    let Some(Update::Refused(Error::Refused(error))) = wait(changes.next()) else {
        panic!("not refused");
    };
    assert_eq!(error.code, "subscription-unavailable");
    assert!(peer.is_quiet(), "again without a pause");
    peer.subscribe("one");
    assert_eq!(wait(changes.next()), Some(Update::Began));
}

#[test]
fn a_daemon_that_takes_a_subscription_and_says_nothing_is_left() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        // Long enough to connect on a busy machine, which is counted too.
        patience: 1_500,
        ..Limits::default()
    });
    let mut changes = changes(&client);
    let _silent = Peer::accept(&listener);
    assert_eq!(wait(changes.next()), Some(Update::Away(Why::Silent)));
    Peer::accept(&listener).subscribe("one");
    assert_eq!(wait(changes.next()), Some(Update::Began));
}

#[test]
fn a_daemon_that_does_not_read_blocks_nobody() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client();
    let mut peer = Peer::accept(&listener);
    // More than the socket holds.
    let params = UpdateSettingsParams {
        target_id: "x".repeat(900_000),
        category: None,
        new_workspace: None,
        autostart: None,
    };
    // Writing the JSON takes a while too, on a busy machine and unoptimised.
    let patience = Duration::from_secs(3);
    let begun = Instant::now();
    let stuck: Vec<_> = (0..4)
        .map(|_| client.call::<UpdateSettings>(&params, patience))
        .collect();
    let small = client.call::<Revision>(&json!({}), patience);
    assert!(begun.elapsed() < patience, "calling waits");
    let results: Vec<_> = stuck.into_iter().map(wait).collect();
    assert_eq!(results[0], Err(Error::Unknown(Unknown::TimedOut)));
    assert_eq!(results[3], Err(Error::NotSent(NotSent::TimedOut)));
    assert_eq!(wait(small), Err(Error::NotSent(NotSent::TimedOut)));
    // Reading goes on meanwhile: the daemon can still say something.
    let mut presences = client.presences();
    assert_eq!(wait(presences.next()), Some(Presence::Here));
    peer.raw(b"nonsense\n");
    assert!(matches!(
        wait(presences.next()),
        Some(Presence::Away(Why::Broken(_)))
    ));
}

#[test]
fn what_a_daemon_would_not_take_is_not_sent() {
    let place = Place::new();
    let listener = place.listen();
    let client = place.client_with(Limits {
        request_bytes: 100,
        waiting: 2,
        in_flight: 1,
        ..Limits::default()
    });
    let mut peer = Peer::accept(&listener);
    let large = client.call::<Revision>(&json!({"x": "y".repeat(100)}), LONG);
    assert_eq!(wait(large), Err(Error::NotSent(NotSent::TooLarge)));
    let _out = ask(&client);
    peer.read_call();
    let _waiting = [ask(&client), ask(&client)];
    assert_eq!(wait(ask(&client)), Err(Error::NotSent(NotSent::Busy)));
}

#[test]
fn a_daemon_that_ends_every_connection_is_not_besieged() {
    let place = Place::new();
    let listener = place.listen();
    // Before the client, whose first attempt may come before the next line here runs. Its
    // clock starts later than this one, so the pauses are never measured too short.
    let begun = Instant::now();
    let _client = place.client();
    // After pauses of 100, 200, 400 and 800 milliseconds.
    for _ in 0..5 {
        listener.accept().unwrap();
    }
    assert!(begun.elapsed() >= Duration::from_millis(1_500));
}

#[test]
fn everything_ends_with_its_owner() {
    let place = Place::new();
    let listener = place.listen();

    // The work ends when nobody needs it any more, and not before.
    let (client, work) = Client::new(Options::new(AppDaemon, place.path()));
    let work = std::thread::spawn(move || block_on(work));
    let mut peer = Peer::accept(&listener);
    let mut changes = changes(&client);
    drop(client);
    peer.subscribe("one");
    assert_eq!(wait(changes.next()), Some(Update::Began));
    drop(changes);
    work.join().unwrap();

    // Whoever still waits when the work is dropped is told so.
    let (client, work) = Client::new(Options::new(AppDaemon, place.path()));
    let mut presences = client.presences();
    let asked = ask(&client);
    drop(work);
    let stopped = Error::NotSent(NotSent::Stopped);
    assert_eq!(wait(asked), Err(stopped.clone()));
    assert_eq!(wait(ask(&client)), Err(stopped));
    assert_eq!(wait(presences.next()), Some(Presence::Connecting));
    assert_eq!(wait(presences.next()), None);
    assert_eq!(wait(self::changes(&client).next()), None);
}

#[test]
fn presence_is_told_as_it_changes() {
    let place = Place::new();
    let client = place.client();
    becomes(&client, &Presence::Away(Why::NotRunning));
    let listener = place.listen();
    becomes(&client, &Presence::Here);
    drop(listener.accept().unwrap());
    drop(listener);
    becomes(&client, &Presence::Away(Why::NotRunning));
}
