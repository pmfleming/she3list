//! The daemon over a private socket in a temporary directory, asked and read with the
//! types of `bar-api` as the shell does it.
//!
//! A method whose parameters could reach the desktop, the hardware or the network is never
//! called here with parameters it accepts.
use super::BarDaemon;
use crate::{
    activity::notifications::{engine::NotificationEngine, service::NotificationService},
    api::{ApiService, Route},
    daemon::{owner::Owner, test_socket::TestSocket},
    examples::{publish, snapshot as full},
    media::MediaService,
    model::BarSnapshot,
    protocol::{METHODS, STREAMS},
    state::StateStore,
};
use bar_api::{
    API, Call, ClientMessage, ClientRequest, Component, ServerMessage, Snapshot, State, WireError,
    events::{Data, Event},
    examples, read_body, read_result,
    replies::{Cancelled, ErrorCode, RequestKind, Subscribed, read_snapshot},
    snapshot::{ReadSnapshot, SnapshotParams},
    status::{
        self,
        media::{MediaControlMode, MediaRequest, operation},
    },
    stream,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use shelllist_daemon_tokio::{SocketSession, TextJsonlService, TextService};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// `daemon::socket::Service` without the D-Bus object it is resolved from.
struct Served(BarDaemon);
impl TextJsonlService for Served {
    async fn call(
        &self,
        session: &SocketSession,
        method: &str,
        params: &str,
    ) -> anyhow::Result<String> {
        let owner = Owner::Socket(session.clone());
        Ok(self.0.call_owned(method, params, Some(owner)).await)
    }
    async fn subscribe(
        &self,
        session: &SocketSession,
        streams: Vec<String>,
    ) -> anyhow::Result<String> {
        let owner = Owner::Socket(session.clone());
        Ok(self
            .0
            .subscribe_owned(streams, Some(owner), session.clone().into())
            .await)
    }
    async fn cancel(&self, session: &SocketSession, id: &str) -> anyhow::Result<String> {
        Ok(self.0.cancel_owned(id, Some(session.owner())).await)
    }
    async fn disconnected(&self, _: &SocketSession) {}
}

struct Peer {
    socket: BufReader<UnixStream>,
    /// Events that came before an answer.
    events: VecDeque<Event>,
}

/// Why a daemon refused. Some codes have no type yet.
fn code(error: &WireError) -> &str {
    match error {
        WireError::Refused(refusal) => &refusal.code,
        other => panic!("{other}"),
    }
}

impl Peer {
    async fn connect(socket: &TestSocket) -> Self {
        Self {
            socket: socket.connect().await,
            events: VecDeque::new(),
        }
    }

    async fn read(&mut self) -> ServerMessage {
        let mut line = String::new();
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.socket.read_line(&mut line),
        );
        assert!(read.await.expect("a line in time").unwrap() > 0);
        ServerMessage::parse(&line).unwrap()
    }

    /// The daemon's answer, still text.
    async fn ask(&mut self, request: ClientRequest) -> String {
        let message = ClientMessage {
            request,
            route: None,
        };
        let line = serde_json::to_string(&message).unwrap() + "\n";
        let socket = self.socket.get_mut();
        socket.write_all(line.as_bytes()).await.unwrap();
        loop {
            match self.read().await {
                ServerMessage::Response { result, .. } => {
                    return result.expect("an answer of the daemon").get().into();
                }
                ServerMessage::Event { event, .. } => {
                    self.events.extend(Event::parse(event.get()).unwrap())
                }
                other => panic!("{other:?}"),
            }
        }
    }

    async fn send(&mut self, method: &str, params: &impl Serialize) -> String {
        self.ask(ClientRequest::Call {
            id: "1".into(),
            method: method.into(),
            params: serde_json::value::to_raw_value(params).unwrap(),
        })
        .await
    }

    async fn call<C: Call>(&mut self, params: &C::Params) -> Result<C::Result, WireError>
    where
        C::Params: Serialize,
        C::Result: DeserializeOwned,
    {
        read_result::<C>(API, &self.send(C::NAME, params).await)
    }

    async fn subscribe(&mut self, streams: &[&str]) -> Result<Subscribed, WireError> {
        let streams = streams.iter().map(|it| (*it).into()).collect();
        let request = ClientRequest::Subscribe {
            id: "2".into(),
            streams,
        };
        read_body(API, &self.ask(request).await)
    }

    async fn cancel(&mut self, request_id: &str) -> Result<Cancelled, WireError> {
        let request = ClientRequest::Cancel {
            id: "3".into(),
            request_id: request_id.into(),
        };
        read_body(API, &self.ask(request).await)
    }

    /// The next event of a stream that has a type.
    async fn event(&mut self) -> Event {
        loop {
            if let Some(event) = self.events.pop_front() {
                return event;
            }
            let ServerMessage::Event { stream, event, .. } = self.read().await else {
                panic!("no event");
            };
            let event = Event::parse(event.get()).unwrap();
            assert_eq!(event.is_some(), State::STREAMS.contains(&stream.as_str()));
            self.events.extend(event);
        }
    }

    /// One event of each stream that has a type: they come from independent tasks.
    async fn events(&mut self) -> BTreeMap<String, Event> {
        let mut events = BTreeMap::new();
        for _ in State::STREAMS {
            let event = self.event().await;
            events.insert(event.stream.clone(), event);
        }
        assert_eq!(events.len(), State::STREAMS.len());
        events
    }
}

/// A daemon that has the parts of all five.
struct World {
    state: StateStore,
    daemon: Option<BarDaemon>,
}

impl World {
    async fn new() -> Self {
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        engine.observe_sharing(Some(true)).await;
        let api = ApiService::new(
            state.clone(),
            NotificationService::native(engine),
            MediaService::default(),
            crate::brightness::BrightnessService::new(state.clone()),
        );
        Self {
            daemon: Some(BarDaemon::new(api, state.clone())),
            state,
        }
    }

    async fn serve(&mut self) -> TestSocket {
        let daemon = self.daemon.take().expect("one socket");
        TestSocket::serve(Arc::new(TextService(Served(daemon)))).await
    }
}

fn states(snapshot: Snapshot) -> BTreeMap<String, State> {
    let states = snapshot.into_states().into_iter();
    let states: BTreeMap<_, _> = states.map(|(stream, it)| (stream.into(), it)).collect();
    assert_eq!(states.len(), State::STREAMS.len());
    states
}

#[tokio::test]
async fn a_subscriber_gets_every_state_and_every_change() -> Result<(), WireError> {
    let mut world = World::new().await;
    publish(&world.state, full()).await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let id = peer.subscribe(STREAMS).await?.subscription.id;
    assert!(peer.events.is_empty(), "an event before its subscription");

    let events = peer.events().await;
    let snapshot = peer
        .call::<ReadSnapshot>(&SnapshotParams::default())
        .await?;
    let media = snapshot.media.as_deref();
    assert_eq!(media, Some(&examples::media()));
    let displays = &snapshot.display_policy.as_ref().unwrap().layout;
    assert_eq!(*displays, examples::display_policy().layout);
    for (stream, state) in states(snapshot) {
        let event = &events[&stream];
        assert_eq!(event.subscription_id, id);
        assert_eq!(event.data, Data::Subscribed(state), "{stream}");
    }

    let empty = BarSnapshot {
        // Equal state is not published again.
        theme: crate::theme::scheme(material_colors::color::Argb::from_u32(0xff008577), false),
        ..Default::default()
    };
    publish(&world.state, empty).await;
    let events = peer.events().await;
    let snapshot = peer
        .call::<ReadSnapshot>(&SnapshotParams::default())
        .await?;
    assert!(!snapshot.media.as_ref().unwrap().available);
    for (stream, state) in states(snapshot) {
        let event = &events[&stream];
        assert_eq!(event.data, Data::Changed(state), "{stream}");
    }

    let cancelled = Cancelled {
        cancelled: id.clone(),
        kind: RequestKind::Subscription,
    };
    assert_eq!(peer.cancel(&id).await?, cancelled);
    let again = peer.cancel(&id).await.unwrap_err();
    assert_eq!(code(&again), ErrorCode::RequestNotFound.as_str());
    let unknown = peer.subscribe(&["unknown.changed"]).await.unwrap_err();
    assert_eq!(code(&unknown), ErrorCode::UnsupportedStream.as_str());
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_snapshot_has_the_streams_that_were_asked_for() -> Result<(), WireError> {
    let mut world = World::new().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let keys = |text: String| -> Vec<String> {
        let data: BTreeMap<String, BTreeMap<String, Value>> = read_body(API, &text).unwrap();
        data["snapshot"].keys().cloned().collect()
    };
    let mut all: Vec<_> = stream::all().map(|it| it.snapshot_key).collect();
    all.sort();
    for everything in [json!({}), Value::Null] {
        assert_eq!(keys(peer.send("bar.snapshot", &everything).await), all);
    }
    let two = json!({"streams": ["media.changed", "updates.changed"]});
    let two = keys(peer.send("bar.snapshot", &two).await);
    assert_eq!(two, ["media", "updates"]);
    let none = keys(peer.send("bar.snapshot", &json!({"streams": []})).await);
    assert!(none.is_empty());
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

/// The refusal of parameters that are not those of the method. Two families have a code
/// of their own for everything.
fn refusal_of_parameters(method: &str) -> ErrorCode {
    match method.split('.').next().unwrap() {
        // These are not looked at where displays are not managed.
        "displayLayout" | "displayProfiles" => ErrorCode::DisplayLayoutFailed,
        "displayFocus" => ErrorCode::DisplayFocusFailed,
        _ => ErrorCode::ValidationError,
    }
}

#[tokio::test]
async fn wrong_parameters_are_refused_with_the_code_of_the_method() {
    let mut world = World::new().await;
    publish(&world.state, full()).await;
    let before = world.state.snapshot().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    for method in METHODS {
        for wrong in [Value::Null, json!("text"), json!({"unexpected": true})] {
            let typed = bar_api::check_params(method, wrong.clone());
            let refused = match typed {
                Err(bar_api::CallError::Params(_)) => true,
                Err(bar_api::CallError::UnknownMethod) => method.starts_with("search."),
                Ok(()) => false,
            };
            if !refused {
                continue;
            }
            let text = peer.send(method, &wrong).await;
            let refusal = read_body::<Value>(API, &text).unwrap_err();
            let expected = refusal_of_parameters(method).as_str();
            assert_eq!(code(&refusal), expected, "{method} {wrong}");
        }
    }
    assert_eq!(world.state.snapshot().await, before);
    drop(peer);
    socket.shutdown().await;
}

/// Calls that are refused before anything happens, and why.
#[tokio::test]
async fn a_refusal_says_by_its_code_why() {
    let mut world = World::new().await;
    publish(&world.state, full()).await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    #[rustfmt::skip]
    let calls = [
        ("media.unknown", json!({}), ErrorCode::UnsupportedMethod),
        ("bar.snapshot", json!({"streams": ["unknown.changed"]}), ErrorCode::ValidationError),
        ("bar.snapshot", json!({"streams": 5}), ErrorCode::ValidationError),
        ("theme.resolve", json!({"seed": "blue", "dark": true}), ErrorCode::ValidationError),
        ("media.operation", json!({"operation": "seek"}), ErrorCode::ValidationError),
        ("media.operation", json!({"operation": "select"}), ErrorCode::ValidationError),
        ("media.operation", json!({"operation": "set-mode", "player_id": "x"}), ErrorCode::ValidationError),
        ("media.operation", json!({"operation": "set-mode", "player_id": "x", "mode": "loud"}), ErrorCode::ValidationError),
        ("media.operation", json!({"operation": "select", "player_id": "x"}), ErrorCode::MediaOperationFailed),
        ("audio.adjust", json!({"delta_percent": 100_000}), ErrorCode::ValidationError),
        ("audio.adjust", json!({"delta_percent": 5}), ErrorCode::UnsupportedDomain),
        ("brightness.set", json!({"percent": 256}), ErrorCode::ValidationError),
        ("notifications.contextAction", json!({"id": 1, "created_unix_ms": 1, "updated_unix_ms": 1, "key": "copy-code"}), ErrorCode::NotificationOperationFailed),
        ("notifications.snoozeSharing", json!({"generation": 9, "minutes": 15}), ErrorCode::NotificationOperationFailed),
        // Where displays are not managed.
        ("displayPolicy.set", json!({"prefer_external": true}), ErrorCode::DisplayPolicyFailed),
        ("displayFocus.reset", json!({}), ErrorCode::DisplayFocusFailed),
        ("displayLayout.confirm", json!({"id": "x"}), ErrorCode::DisplayLayoutFailed),
    ];
    assert!(!crate::display_policy::enabled());
    for (method, params, expected) in calls {
        let text = peer.send(method, &params).await;
        let refusal = read_body::<Value>(API, &text).expect_err(method);
        assert_eq!(code(&refusal), expected.as_str(), "{method} {params}");
    }
    drop(peer);
    socket.shutdown().await;
}

/// Only callers over D-Bus can come without a connection or with text that is no JSON.
#[tokio::test]
async fn a_method_of_a_connection_needs_one() {
    let daemon = World::new().await.daemon.take().unwrap();
    for (method, params) in [
        ("media.operation", "{"),
        ("search.query", "{}"),
        ("search.query", "{"),
    ] {
        let text = daemon.call_owned(method, params, None).await;
        let refusal = read_body::<Value>(API, &text).unwrap_err();
        let expected = ErrorCode::OwnerRequired.as_str();
        assert_eq!(code(&refusal), expected, "{method} {params}");
    }
}

#[tokio::test]
async fn a_player_is_chosen_and_keeps_its_mode() -> Result<(), WireError> {
    let mut world = World::new().await;
    let mut sample = full();
    let first = sample.media.players[0].clone();
    let mut second = first.clone();
    second.id = "org.mpris.MediaPlayer2.second".into();
    sample.media.players.push(second.clone());
    publish(&world.state, sample).await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let request = |operation: &str, player_id: Option<&str>, mode| MediaRequest {
        operation: operation.into(),
        player_id: player_id.map(Into::into),
        offset_seconds: None,
        mode,
    };

    let tracks = Some(MediaControlMode::Tracks);
    let set = request(operation::SET_MODE, Some(&second.id), tracks);
    let done = peer.call::<status::MediaOperation>(&set).await?;
    let players = done.media.unwrap().players;
    assert_eq!(players[1].control_mode, MediaControlMode::Tracks);

    let cycle = request(operation::CYCLE, None, None);
    let done = peer.call::<status::MediaOperation>(&cycle).await?;
    let media = done.media.unwrap();
    assert_eq!(done.player_id, Some(second.id.clone()));
    assert_eq!(media.pinned_player, Some(second.id.clone()));

    let automatic = request(operation::AUTOMATIC, None, None);
    let done = peer.call::<status::MediaOperation>(&automatic).await?;
    let media = done.media.unwrap();
    assert_eq!(media.pinned_player, None);
    assert_eq!(media.players[1].control_mode, MediaControlMode::Tracks);

    let select = request(operation::SELECT, Some(&first.id), None);
    let text = peer.send("media.operation", &select).await;
    let done = read_result::<status::MediaOperation>(API, &text)?;
    assert_eq!(done.player_id, Some(first.id));
    // The published state comes beside it, and can be compared with events.
    let published = read_snapshot(&text)?.unwrap().media.unwrap();
    assert_eq!(Some(published.state), done.media);
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_theme_is_tried_or_set() -> Result<(), WireError> {
    let mut world = World::new().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let before = world.state.snapshot().await.theme;
    let request = status::theme::ThemeRequest {
        seed: "#008577".into(),
        dark: true,
    };
    let tried = peer.call::<status::ResolveTheme>(&request).await?;
    assert_ne!(tried, before);
    assert_eq!(world.state.snapshot().await.theme, before);
    let set = peer.call::<status::ConfigureTheme>(&request).await?;
    assert_eq!(set, tried);
    assert_eq!(world.state.snapshot().await.theme, tried);
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_search_answers_from_the_newest_catalog_of_its_owner() {
    let mut world = World::new().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let query = json!({"owner": "example", "revision": 1, "generation": 9, "query": "cafe"});
    let catalog = json!({"owner": "example", "revision": 1, "items": [
        {"key": "a", "title": "Café", "score": 0.25}, {"key": "b", "title": "Beta", "score": 0.5},
    ]});
    let early = peer.send("search.query", &query).await;
    let early = read_body::<Value>(API, &early).unwrap_err();
    assert_eq!(code(&early), "catalog-not-found");
    // The same once more changes nothing; another one needs a newer revision.
    let other = json!({"owner": "example", "revision": 1, "items": []});
    for (catalog, expected) in [
        (&catalog, None),
        (&catalog, None),
        (&other, Some("stale-catalog")),
    ] {
        let text = peer.send("search.catalog", catalog).await;
        let result = read_body::<Value>(API, &text);
        assert_eq!(result.as_ref().err().map(code), expected);
    }
    let text = peer.send("search.query", &query).await;
    let found: Value = read_body(API, &text).unwrap();
    assert_eq!(found["keys"], json!(["a"]));
    assert_eq!(found["generation"], 9);
    let text = peer
        .send("search.release", &json!({"owner": "example"}))
        .await;
    assert!(read_body::<Value>(API, &text).is_ok());
    let gone = peer.send("search.query", &query).await;
    assert!(read_body::<Value>(API, &gone).is_err());
    drop(peer);
    socket.shutdown().await;
}

#[tokio::test]
async fn the_settings_of_notifications_are_answered_as_they_are_kept() -> Result<(), WireError> {
    use bar_api::notifications::{
        ReadingRequest, SetReading, SetSettings, SharingRequest, SnoozeSharing,
        settings::{Settings, SettingsPatch},
    };
    let mut world = World::new().await;
    let mut shown = full();
    shown.workspaces.monitors = vec![crate::model::MonitorState {
        id: 1,
        name: "eDP-1".into(),
        focused: true,
        active_workspace_id: None,
        active_workspace_address: None,
    }];
    publish(&world.state, shown).await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    for reading in [true, false] {
        let monitor = "eDP-1".into();
        let request = ReadingRequest { monitor, reading };
        assert_eq!(peer.call::<SetReading>(&request).await?, reading);
    }
    let state = peer
        .call::<SetSettings>(&SettingsPatch {
            countdown: Some(true),
            code_expiry_seconds: Some(60),
            history_days: Some(30),
        })
        .await?;
    let settings = Settings {
        countdown: true,
        code_expiry_seconds: 60,
        history_days: 30,
    };
    assert_eq!(state.settings, Some(settings));
    let state = peer
        .call::<SnoozeSharing>(&SharingRequest {
            generation: 1,
            minutes: 0,
        })
        .await?;
    assert!(state.sharing.unwrap().until_sharing_ends);
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

/// Every typed method, at each daemon that its declaration names. One that takes any
/// parameters acts when it is sent, such as `displayFocus.reset`; for these it is only
/// looked up who would serve them.
#[tokio::test]
async fn a_daemon_answers_every_method_that_its_types_give_it() {
    let unreadable = json!("text");
    // The methods of the others are not lines of JSON any more.
    let mut lines = Component::ALL.to_vec();
    lines.retain(|it| !matches!(it, Component::Power | Component::Activity));
    for component in lines {
        let state = StateStore::for_component(component);
        let api = ApiService::without_audio(
            state.clone(),
            NotificationService::native(NotificationEngine::new(state.clone()).await),
            MediaService::default(),
            crate::brightness::BrightnessService::new(state.clone()),
        );
        let daemon = BarDaemon::new(api.serving(component), state.clone());
        let socket = TestSocket::serve(Arc::new(TextService(Served(daemon)))).await;
        let mut peer = Peer::connect(&socket).await;
        for method in bar_api::methods() {
            let named = bar_api::method_sockets(method).contains(&component.name());
            assert_eq!(state.owns_method(method), named, "{method}");
            let served = Route::find(component, method).is_some();
            assert_eq!(served, named, "{method} at {}", component.name());
            let harmless = bar_api::check_params(method, unreadable.clone()).is_err();
            if harmless {
                let reply = peer.send(method, &unreadable).await;
                let refusal = read_body::<Value>(API, &reply).expect_err(method);
                let unsupported = code(&refusal) == ErrorCode::UnsupportedMethod.as_str();
                assert_eq!(unsupported, !named, "{method}: {refusal}");
            }
        }
        drop(peer);
        socket.shutdown().await;
    }
}
