//! The daemon over a private socket in a temporary directory, asked and read with the
//! types of `bar-api` as the shell does it.
//!
//! A method whose parameters could reach the desktop, the hardware or the network is never
//! called here with parameters it accepts.
use super::BarDaemon;
use crate::{
    activity::{
        ActivityService,
        notifications::{engine::NotificationEngine, service::NotificationService},
    },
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
    activity::{self, agenda},
    events::{Data, Event},
    examples,
    power::{battery, operations},
    read_body, read_result,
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

/// A daemon that has the parts of all five, in a temporary directory.
struct World {
    state: StateStore,
    daemon: Option<BarDaemon>,
    _directory: tempfile::TempDir,
}

impl World {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        engine.observe_sharing(Some(true)).await;
        let api = ApiService::new(
            state.clone(),
            ActivityService::in_dir(state.clone(), directory.path()).await,
            NotificationService::native(engine),
            MediaService::default(),
            crate::brightness::BrightnessService::new(state.clone()),
        );
        Self {
            daemon: Some(BarDaemon::new(api, state.clone())),
            state,
            _directory: directory,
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
    let battery = snapshot.battery.as_deref().unwrap();
    assert_eq!(battery.devices, examples::battery().devices);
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
    let two = json!({"streams": ["media.changed", "timezone.changed"]});
    let two = keys(peer.send("bar.snapshot", &two).await);
    assert_eq!(two, ["media", "timezone"]);
    let none = keys(peer.send("bar.snapshot", &json!({"streams": []})).await);
    assert!(none.is_empty());
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

/// The refusal of parameters that are not those of the method. Three families have a code
/// of their own for everything.
fn refusal_of_parameters(method: &str) -> ErrorCode {
    match method.split('.').next().unwrap() {
        "location" | "locations" => ErrorCode::LocationError,
        "agenda" => ErrorCode::AgendaError,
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
            if !refused || method.starts_with("location.") {
                // `location.` asks the system bus before it refuses.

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
    let place = |name: &str, timezone: &str| json!({"name": name, "timezone": timezone, "latitude": 1.0, "longitude": 1.0});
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
        ("battery.history", json!({"hours": 7}), ErrorCode::ValidationError),
        ("battery.setThresholds", json!({"battery_id": "BAT0", "start_percent": 80, "end_percent": 60}), ErrorCode::ValidationError),
        ("battery.operation.start", json!({"method": "battery.history", "params": {}}), ErrorCode::ValidationError),
        ("battery.operation.status", json!({"operation_id": "x"}), ErrorCode::OperationNotFound),
        ("battery.operation.cancel", json!({"operation_id": "x"}), ErrorCode::OperationNotFound),
        ("activity.queryRange", json!({"from_unix_ms": 2, "to_unix_ms": 1}), ErrorCode::ActivityQueryFailed),
        ("activity.queryRange", json!({"from_unix_ms": 2}), ErrorCode::ValidationError),
        ("todos.create", json!({"title": " "}), ErrorCode::TodoCreateFailed),
        ("todos.complete", json!({"id": "x"}), ErrorCode::TodoCompleteFailed),
        ("todos.delete", json!({"id": "x"}), ErrorCode::TodoDeleteFailed),
        ("locations.search", json!({"query": "x"}), ErrorCode::LocationError),
        ("locations.add", json!({"place": {"name": "x"}, "revision": 1}), ErrorCode::LocationError),
        ("locations.add", json!({"place": {"unexpected": 1}, "revision": 1}), ErrorCode::LocationError),
        ("locations.add", json!({"place": place("x", "Nowhere/Example"), "revision": 1}), ErrorCode::LocationError),
        ("locations.add", json!({"place": place("Porto", "Europe/Lisbon"), "revision": 9}), ErrorCode::LocationError),
        ("locations.remove", json!({"id": "weather:home", "revision": 1}), ErrorCode::LocationError),
        ("agenda.get", json!({"id": "x"}), ErrorCode::AgendaError),
        ("agenda.create", json!({"request_id": "x", "item": {"kind": "other", "title": "x"}}), ErrorCode::AgendaError),
        ("agenda.schedule", json!({"mode": "date", "start_text": "x", "end_text": "", "timezone": "Europe/Lisbon"}), ErrorCode::AgendaError),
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
        ("battery.operation.start", "{}"),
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

#[tokio::test]
async fn an_operation_of_the_battery_ends_with_the_answer_of_its_method() -> Result<(), WireError> {
    let mut world = World::new().await;
    publish(&world.state, full()).await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    // The method itself refuses these, before it reaches the hardware.
    let start = operations::StartOperation {
        method: battery::SetThresholds::NAME.into(),
        params: Value::Null,
    };
    let started = peer.call::<operations::Start>(&start).await?;
    assert_eq!(started.state, operations::OperationState::Running);
    assert!(started.result::<battery::SetThresholds>().is_none());
    let lookup = operations::LookupOperation {
        operation_id: started.id.clone(),
    };
    let finished = loop {
        let now = peer.call::<operations::Status>(&lookup).await?;
        if now.state == operations::OperationState::Finished {
            break now;
        }
        tokio::task::yield_now().await;
    };
    assert_eq!(finished.id, started.id);
    assert!(!finished.cancellation_requested);
    let refused = finished.result::<battery::SetThresholds>().unwrap();
    let expected = ErrorCode::ValidationError.as_str();
    assert_eq!(code(&refused.unwrap_err()), expected);
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_place_is_added_and_removed() -> Result<(), WireError> {
    use activity::{
        AddLocation, RemoveLocation,
        location::{Add, Remove},
    };
    let mut world = World::new().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;
    let place = examples::location_control().effective_place.unwrap();
    let add = Add {
        place: place.clone(),
        revision: 1,
    };
    let added = peer.call::<AddLocation>(&add).await?;
    let rows = &added.activity.locations;
    let row = rows.iter().find(|it| it.id == added.id).unwrap();
    assert_eq!(row.place, Some(place));
    assert!(row.removable);
    let remove = Remove {
        id: added.id.clone(),
        revision: 2,
    };
    let removed = peer.call::<RemoveLocation>(&remove).await?;
    assert_eq!(removed.id, added.id);
    let rows = &removed.activity.locations;
    assert!(rows.iter().all(|it| it.id != added.id));
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

/// In the temporary directory.
#[tokio::test]
async fn an_item_of_the_agenda_from_its_creation_to_its_receipt() -> Result<(), WireError> {
    use activity::{
        CreateItem, CreateTodo, DeleteItem, GetItem, ListAgenda, MarkDays, PatchItem, ReadReceipt,
        ReadSchedule, calendar::CreateTodoRequest,
    };
    use agenda::{
        ChecklistStep, Create, Delete, EventDetails, Get, ItemKind, ItemPatch, Link, ListRequest,
        Marker, MarkersRequest, NewItem, Patch, Receipt, Schedule, ScheduleMode, TaskDetails,
    };
    let mut world = World::new().await;
    let socket = world.serve().await;
    let mut peer = Peer::connect(&socket).await;

    let typed = |mode, start: &str, end: &str| agenda::Request {
        mode,
        start_text: start.into(),
        end_text: end.into(),
        timezone: "Europe/Lisbon".into(),
    };
    let days = typed(ScheduleMode::Date, "2026-01-15", "2026-01-16");
    let days = peer.call::<ReadSchedule>(&days).await?;
    assert_eq!(days.start_date.as_deref(), Some("2026-01-15"));
    assert_eq!(days.end_date.as_deref(), Some("2026-01-16"));
    assert_eq!((days.start_unix_ms, days.timezone), (None, None));
    let hour = typed(
        ScheduleMode::Timed,
        "2026-01-15T09:00:00+00:00",
        "2026-01-15T10:00:00+00:00",
    );
    let schedule = peer.call::<ReadSchedule>(&hour).await?;
    let expected = Schedule {
        mode: ScheduleMode::Timed,
        start_date: None,
        end_date: None,
        start_unix_ms: Some(1_768_467_600_000),
        end_unix_ms: Some(1_768_471_200_000),
        timezone: Some("Europe/Lisbon".into()),
    };
    assert_eq!(schedule, expected);

    let create = Create {
        request_id: "task-1".into(),
        item: NewItem {
            kind: ItemKind::Task,
            title: "Write release".into(),
            notes: "Example".into(),
            links: vec![Link {
                id: "link".into(),
                label: "Notes".into(),
                url: "https://notes.example/1".into(),
            }],
            schedule,
            event: None,
            task: Some(TaskDetails {
                priority: 7,
                status: "open".into(),
                completed: false,
                completed_unix_ms: None,
                checklist: vec![ChecklistStep {
                    id: "step".into(),
                    text: "Run tests".into(),
                    checked: false,
                }],
            }),
        },
    };
    let created = peer.call::<CreateItem>(&create).await?;
    let task = created.item.clone().unwrap();
    assert_eq!(task.revision, 1);
    assert_eq!(task.links, create.item.links);
    assert_eq!(task.schedule, create.item.schedule);
    assert_eq!(task.task, create.item.task);
    assert!(task.capabilities.write && task.capabilities.complete);
    let again = peer.call::<CreateItem>(&create).await?;
    assert_eq!(again, created, "the same request is done once");
    let receipt = |id: &str| Receipt {
        request_id: id.into(),
    };
    let kept = peer.call::<ReadReceipt>(&receipt("task-1")).await?;
    assert_eq!(kept, Some(created));
    assert_eq!(peer.call::<ReadReceipt>(&receipt("unknown")).await?, None);

    let event = Create {
        request_id: "event-1".into(),
        item: NewItem {
            kind: ItemKind::Event,
            title: "Unscheduled event".into(),
            notes: String::new(),
            links: vec![],
            schedule: Schedule::default(),
            event: Some(EventDetails {
                location: "Room 1".into(),
                people: vec!["Example".into()],
                status: "confirmed".into(),
            }),
            task: None,
        },
    };
    let event = peer.call::<CreateItem>(&event).await?.item.unwrap();
    assert_eq!(event.event.unwrap().people, ["Example"]);

    let get = Get {
        id: task.id.clone(),
    };
    assert_eq!(peer.call::<GetItem>(&get).await?.item, task);
    let list = |query: &str, limit| ListRequest {
        query: query.into(),
        day: None,
        cursor: None,
        limit: Some(limit),
    };
    assert_eq!(peer.call::<ListAgenda>(&list("", 10)).await?.items.len(), 2);
    let found = peer.call::<ListAgenda>(&list("release", 1)).await?;
    let found: Vec<_> = found.items.iter().map(|it| &it.id).collect();
    assert_eq!(found, [&task.id]);
    let january = MarkersRequest {
        from_date: "2026-01-01".into(),
        to_date: "2026-01-31".into(),
    };
    let marked = Marker {
        date: "2026-01-15".into(),
        event: false,
        task: true,
    };
    let mut days = peer.call::<MarkDays>(&january).await?.days;
    assert_eq!(days.len(), 31);
    days.retain(|day| day.event || day.task);
    assert_eq!(days, [marked]);

    let patch = |request: &str, title: &str| Patch {
        request_id: request.into(),
        id: task.id.clone(),
        expected_revision: 1,
        patch: ItemPatch {
            title: Some(title.into()),
            ..ItemPatch::default()
        },
    };
    let patched = peer.call::<PatchItem>(&patch("patch-1", "Release")).await?;
    let patched = patched.item.unwrap();
    assert_eq!((patched.title.as_str(), patched.revision), ("Release", 2));
    assert_eq!(patched.task, task.task, "what was not sent stays");
    let stale = peer.call::<PatchItem>(&patch("patch-2", "Lost")).await;
    assert_eq!(code(&stale.unwrap_err()), ErrorCode::AgendaError.as_str());

    let delete = Delete {
        request_id: "delete-1".into(),
        id: task.id.clone(),
        expected_revision: 2,
    };
    let deleted = peer.call::<DeleteItem>(&delete).await?;
    assert_eq!(deleted.deleted_id, Some(task.id));
    assert_eq!(deleted.item, None);
    let kept = peer.call::<ReadReceipt>(&receipt("delete-1")).await?;
    assert_eq!(kept, Some(deleted));

    let todo = CreateTodoRequest {
        title: "Plan".into(),
        due_unix_ms: None,
        due_date: Some("2026-01-15".into()),
        priority: 2,
    };
    let todo = peer.call::<CreateTodo>(&todo).await?;
    assert_eq!(todo.due_date.as_deref(), Some("2026-01-15"));
    assert_eq!((todo.priority, todo.completed), (2, false));
    drop(peer);
    socket.shutdown().await;
    Ok(())
}

/// Every typed method, at each daemon that its declaration names. One that takes any
/// parameters acts when it is sent, such as `powerSleep.suspend`; for these it is only
/// looked up who would serve them.
#[tokio::test]
async fn a_daemon_answers_every_method_that_its_types_give_it() {
    let unreadable = json!("text");
    for component in Component::ALL {
        let directory = tempfile::tempdir().unwrap();
        let state = StateStore::for_component(component);
        let api = ApiService::without_audio(
            state.clone(),
            Some(ActivityService::in_dir(state.clone(), directory.path()).await),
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
            // The daemon keeps the operations of the battery itself.
            let operation = method.starts_with("battery.operation.");
            if !operation {
                let served = Route::find(component, method).is_some();
                assert_eq!(served, named, "{method} at {}", component.name());
            }
            // `location.` asks the system bus before it refuses.
            let harmless = bar_api::check_params(method, unreadable.clone()).is_err()
                && !method.starts_with("location.");
            assert!(harmless || !operation, "{method}");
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
