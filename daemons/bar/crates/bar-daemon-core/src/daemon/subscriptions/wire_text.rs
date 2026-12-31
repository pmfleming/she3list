//! The exact text of the messages of every bar daemon, one line for each: a name, a
//! tab and the text.
//!
//! `api/bar/test_support/wire-v2.txt` was written by this module before any type moved to
//! `bar-api`. It is frozen: a difference is a change of the wire. The crate reads the
//! same file with its own types.
//!
//! Three sources: the registry, the offline fixtures of `crate::protocol`, and the
//! daemon itself, asked over a private socket in a temporary directory. A method whose
//! parameters could reach the desktop, the hardware or the network is never called
//! here with parameters it accepts.
use super::BarDaemon;
use crate::{
    activity::{
        ActivityService,
        notifications::{engine::NotificationEngine, service::NotificationService},
    },
    api::{self, ApiService},
    daemon::{owner::Owner, test_socket::TestSocket},
    media::MediaService,
    model::{BarSnapshot, LocationControl, LocationSource, MediaSource, MediaSourceService},
    protocol::{self, METHODS, STREAMS, stream},
    state::StateStore,
};
use serde_json::{Value, json, value::RawValue};
use shelllist_daemon_tokio::{SocketSession, TextJsonlService, TextService};
use std::{collections::HashSet, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// 2025-12-22, the moment of the examples; no line depends on when the test runs.
const NOW_MS: i64 = 1_766_400_000_000;
const PLACE: &str = "Lisbon";

struct Lines {
    all: Vec<(String, String)>,
    seen: HashSet<(String, String)>,
    /// What differs from run to run, and what stands for it.
    aliases: Vec<(String, String)>,
    /// The town and the coordinates of the older fixtures.
    town: String,
    town_at: (f64, f64),
}

impl Lines {
    fn new() -> Self {
        let sample = protocol::contract_fixture().unwrap()["snapshot"].take();
        let place = &sample["activity"]["weather"];
        Self {
            all: Vec::new(),
            seen: HashSet::new(),
            aliases: Vec::new(),
            town: place["location"].as_str().unwrap().into(),
            town_at: (
                place["latitude"].as_f64().unwrap(),
                place["longitude"].as_f64().unwrap(),
            ),
        }
    }

    /// `kind` is the first word or words of the name; the same text is kept once for each.
    fn add(&mut self, kind: &str, label: &str, text: &str) {
        let text = self.pinned(text);
        if self.seen.insert((kind.to_owned(), text.clone())) {
            let name = format!("{kind} {label}").trim_end().to_owned();
            assert!(
                self.all.iter().all(|(other, _)| *other != name),
                "two messages are named {name}"
            );
            self.all.push((name, text));
        }
    }

    /// Files a message under what it is: the caller names only where it came from.
    fn message(&mut self, method: Option<&str>, label: &str, text: &str) {
        let value: Value = serde_json::from_str(text).unwrap();
        let method = method.unwrap_or_else(|| asked_by(label));
        let kind = match (value["stream"].as_str(), value["ok"].as_bool()) {
            (Some(stream), _) => format!("event {stream}"),
            (_, Some(true)) => format!("reply {method}"),
            (_, Some(false)) => format!("refusal {method}"),
            _ => panic!("{label} is no message: {text}"),
        };
        self.add(&kind, label, text);
    }

    /// Every message inside a fixture, and the parameters beside them.
    fn fixture(&mut self, method: Option<&str>, path: &str, value: &Value) {
        let Value::Object(fields) = value else {
            if let Value::Array(values) = value {
                for (index, value) in values.iter().enumerate() {
                    self.fixture(method, &format!("{path}.{index}"), value);
                }
            }
            return;
        };
        if value["protocol"] == protocol::NAME
            && (fields.contains_key("ok") || fields.contains_key("stream"))
        {
            // A snapshot belongs to every method; the fixtures name none for it.
            let snapshot = value["data"].get("snapshot").is_some()
                && value["data"].as_object().unwrap().len() == 1;
            let method = if snapshot {
                Some("bar.snapshot")
            } else if path.starts_with("battery.operationFinished.") {
                // The method that is named there is the one that was started.
                Some("battery.operation.status")
            } else {
                method
            };
            return self.message(method, path, &value.to_string());
        }
        let named = fields.get("method").and_then(Value::as_str);
        let method = named.or(method);
        if let (Some(method), Some(params)) = (method, fields.get("params")) {
            self.add(&format!("request {method}"), path, &params.to_string());
        }
        for (key, value) in fields {
            let method = METHODS.iter().find(|name| *name == key).copied().or(method);
            self.fixture(method, &format!("{path}.{key}"), value);
        }
    }

    fn pinned(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (from, to) in &self.aliases {
            text = text.replace(from, to);
        }
        let value: Value = serde_json::from_str(&text).unwrap();
        let mut changes = Vec::new();
        self.volatile(&value, &mut changes);
        for (key, from, to) in changes {
            for end in [",", "}"] {
                text = text.replace(
                    &format!("\"{key}\":{from}{end}"),
                    &format!("\"{key}\":{to}{end}"),
                );
            }
        }
        text.replace(&self.town, PLACE)
    }

    fn volatile(&self, value: &Value, changes: &mut Vec<(String, String, String)>) {
        match value {
            Value::Array(values) => values.iter().for_each(|it| self.volatile(it, changes)),
            Value::Object(fields) => {
                for (key, value) in fields {
                    self.volatile(value, changes);
                    let near = |town: f64| value.as_f64().is_some_and(|it| (it - town).abs() < 0.2);
                    let filled = value.as_str().is_some_and(|it| !it.is_empty());
                    let to = match key.as_str() {
                        "epoch" | "previous_epoch" if value.as_str().is_some_and(is_entropy) => {
                            json!("example-epoch")
                        }
                        "today" => json!("2025-12-22"),
                        // The older fixtures describe a real battery.
                        "vendor" if filled => json!("Example Cells"),
                        "model" if filled => json!("EX-100"),
                        "serial" if filled => json!("EXAMPLE-0001"),
                        "backend" if filled => json!("example-sysfs"),
                        "latitude" if near(self.town_at.0) => json!(38.7223),
                        "longitude" if near(self.town_at.1) => json!(-9.1393),
                        _ => continue,
                    };
                    changes.push((key.clone(), value.to_string(), to.to_string()));
                }
            }
            _ => {}
        }
    }
}

fn is_entropy(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The method a message of a fixture answers, where the fixture does not say.
fn asked_by(path: &str) -> &'static str {
    [
        ("battery.history", "battery.history"),
        ("battery.windows", "battery.history"),
        ("battery.operationStarted", "battery.operation.start"),
        ("battery.operationCancelled", "battery.operation.cancel"),
        ("battery.operation", "battery.operation.status"),
        ("battery.restorationFailed", "battery.cancelCalibration"),
        ("display.invalidDraft", "displayLayout.preview"),
        ("query.errors.list", "notifications.list"),
        ("query.errors.history", "notifications.queryHistory"),
        ("query.errors", "notifications.queryCenter"),
    ]
    .into_iter()
    .find_map(|(prefix, method)| path.starts_with(prefix).then_some(method))
    .unwrap_or("-")
}

/// A state of every stream where, for the first subjects to move, everything optional
/// is present. The examples the fixtures use are the sparse ones.
fn full() -> BarSnapshot {
    let mut snapshot: BarSnapshot =
        serde_json::from_value(protocol::contract_fixture().unwrap()["snapshot"].take()).unwrap();
    let error = Some("Example \"é\" 🦀\n\t\\ \u{1} </x>".to_owned());

    let media = &mut snapshot.media;
    media.pinned_player = media.active_player.clone();
    media.error.clone_from(&error);
    let player = &mut media.players[0];
    player.owner = ":1.42".into();
    player.metadata_sources = [("title", "web"), ("art_url", "web")]
        .map(|(key, value)| (key.into(), value.into()))
        .into();
    player.playback_rate = 1.25;
    let mut other = player.clone();
    other.id.push_str(".instance42");
    other.source = Some(MediaSource {
        url: "https://media.example/episode".into(),
        service: None,
    });
    for (service, control_mode, content_type, content_type_source) in [
        ("youtube", "tracks", "video", "mpris"),
        ("vimeo", "seek", "podcast", "url"),
        ("soundcloud", "automatic", "audiobook", "unknown"),
        ("pocketcasts", "automatic", "unknown", "unknown"),
        ("audible", "automatic", "music", "unknown"),
    ] {
        let service: MediaSourceService = serde_json::from_value(json!(service)).unwrap();
        let mut next = other.clone();
        next.id = format!("org.mpris.MediaPlayer2.example{}", media.players.len());
        next.source.as_mut().unwrap().service = Some(service);
        next.control_mode = serde_json::from_value(json!(control_mode)).unwrap();
        next.content_type = serde_json::from_value(json!(content_type)).unwrap();
        next.content_type_source = serde_json::from_value(json!(content_type_source)).unwrap();
        media.players.push(next);
    }
    other.source = None;
    media.players.push(other);

    snapshot.workarea.available = true;
    let insets = json!({"left": 0.0, "top": 28.0, "right": 0.0, "bottom": 0.0});
    snapshot.workarea.monitors =
        [("DP-1".to_owned(), serde_json::from_value(insets).unwrap())].into();

    snapshot.audio.error.clone_from(&error);
    snapshot.brightness.error.clone_from(&error);

    let place: crate::location_place::Place = serde_json::from_value(json!({
        "name": "Porto", "country": "Portugal", "region": "Norte",
        "timezone": "Europe/Lisbon", "latitude": 41.15, "longitude": -8.61
    }))
    .unwrap();
    let timezone = &mut snapshot.timezone;
    timezone.location_control = Some(LocationControl {
        available: true,
        revision: 7,
        manual: true,
        paused: true,
        uncertain: true,
        effective_place: Some(place.clone()),
        operation_id: Some("example-operation".into()),
        operation_status: Some("committed".into()),
    });
    timezone.location_error = Some("Location service unavailable".into());
    timezone.error.clone_from(&error);

    let activity = &mut snapshot.activity;
    let event = activity.next_event.as_mut().unwrap();
    event.start_date = Some("2026-01-15".into());
    event.end_date = Some("2026-01-15".into());
    activity.agenda = Some(bar_api::activity::agenda::CatalogInfo {
        catalog_revision: 4,
        import_revision: 2,
        today: "2025-12-22".into(),
        timezone: "Europe/Lisbon".into(),
    });
    activity.location_catalog = Some(
        serde_json::from_value(json!({"revision": 3, "writable": true, "status": "Saved"}))
            .unwrap(),
    );
    activity.error.clone_from(&error);
    activity.sources[0].error.clone_from(&error);
    let mut row = activity.locations[0].clone();
    row.clock.timezone = place.timezone.clone();
    row.clock.label = place.name.clone();
    row.clock.city = place.name.clone();
    row.current = true;
    row.removable = true;
    row.has_coordinates = true;
    row.place = Some(place.clone());
    row.location_mode = Some("automatic".into());
    row.location_source = Some(LocationSource::Ip);
    row.accuracy_meters = Some(26_000.0);
    row.verified_unix_ms = Some(NOW_MS - 600_000);
    let mut weather = activity.weather.clone();
    weather.available = true;
    weather.error.clone_from(&error);
    let hour = weather.hourly[0].clone();
    let day = weather.daily[0].clone();
    weather.hourly = (0..3)
        .map(|index| {
            let mut hour = hour.clone();
            hour.time_unix_ms = NOW_MS + index * 3_600_000;
            hour.temperature_c = 9.5 + index as f64;
            hour
        })
        .collect();
    weather.daily = (0..3)
        .map(|index| {
            let mut day = day.clone();
            day.date_unix_ms += index * 86_400_000;
            day.sunrise_unix_ms += index * 86_400_000;
            day.sunset_unix_ms += index * 86_400_000;
            day.low_c -= index as f64;
            day
        })
        .collect();
    row.weather = Some(weather.clone());
    row.has_weather = true;
    // No forecast: the sun comes from the coordinates.
    let mut computed = row.clone();
    computed.id = "city:computed".into();
    computed.location_source = Some(LocationSource::Manual);
    computed.location_mode = Some("manual".into());
    computed.weather.as_mut().unwrap().available = false;
    // A place where the sun does not rise on this day.
    let mut polar = computed.clone();
    polar.id = "city:polar".into();
    polar.location_source = Some(LocationSource::NonIp);
    polar.clock.timezone = "Arctic/Longyearbyen".into();
    let sky = polar.weather.as_mut().unwrap();
    sky.timezone = "Arctic/Longyearbyen".into();
    (sky.latitude, sky.longitude) = (78.22, 15.64);
    // A timezone nobody knows: no clock and no sun.
    let mut nowhere = computed.clone();
    nowhere.id = "clock:Nowhere/Example".into();
    nowhere.location_source = Some(LocationSource::Unknown);
    nowhere.clock.timezone = "Nowhere/Example".into();
    nowhere.weather.as_mut().unwrap().timezone = "Nowhere/Example".into();
    let mut bare = nowhere.clone();
    bare.id = "clock:bare".into();
    bare.weather = None;
    bare.has_weather = false;
    bare.current = false;
    bare.lunar = None;
    // Hours that no forecast window was made for.
    let mut raw = weather;
    raw.id = "raw".into();
    activity.locations = vec![row, computed, polar, nowhere, bare];
    let now = chrono::DateTime::from_timestamp_millis(NOW_MS).unwrap();
    crate::activity::presentation::update(activity, now);
    raw.display = None;
    raw.hourly[0].display = None;
    raw.daily[0].display = None;
    activity.weather_locations.push(raw);
    activity.locations[4].subsolar = None;

    let battery = &mut snapshot.battery;
    battery.error.clone_from(&error);
    battery.protection.error.clone_from(&error);
    battery.devices[0].protection.error.clone_from(&error);
    battery.history.points = (0..4)
        .map(|index| crate::model::BatteryHistoryPoint {
            timestamp_ms: 1_768_464_000_000 + index * 120_000,
            active_time_ms: index * 120_000,
            continuous: index != 2,
            mode: "charging".into(),
            percentage: 70 + index as u8,
            power_watts: 21.5,
            power_valid: (index > 0).then_some(index != 3),
            time_to_full_seconds: (index == 1).then_some(1800),
            charging: true,
            plugged: true,
        })
        .collect();
    battery.history.energy = crate::battery::derived::energy(&battery.history.points);
    let mut second = battery.devices[0].clone();
    second.id = "BAT1".into();
    second.present = false;
    second.display = None;
    second.energy_now_wh = None;
    second.energy_full_wh = None;
    second.energy_full_design_wh = None;
    second.voltage_volts = None;
    second.health_percent = None;
    second.cycles = None;
    battery.devices.push(second);
    snapshot
}

async fn publish(state: &StateStore, snapshot: BarSnapshot) {
    state.update_theme(snapshot.theme).await;
    state.update_activity(snapshot.activity).await;
    state.update_workspaces(snapshot.workspaces).await;
    state.update_work_area(snapshot.workarea).await;
    state.update_compositor(snapshot.compositor).await;
    state.update_media(snapshot.media).await;
    state.update_audio(snapshot.audio).await;
    state.update_brightness(snapshot.brightness).await;
    state.update_battery(snapshot.battery).await;
    state.update_power_profile(snapshot.power_profile).await;
    state.update_power_sleep(snapshot.power_sleep).await;
    state.update_sleep_policy(snapshot.sleep_policy).await;
    state.update_display_policy(snapshot.display_policy).await;
    state.update_osd_hardware(snapshot.osd_hardware).await;
    state.update_notifications(snapshot.notifications).await;
    state
        .update_notification_active(snapshot.notification_active)
        .await;
    state.update_updates(snapshot.updates).await;
    state.update_timezone(snapshot.timezone).await;
}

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

#[derive(serde::Deserialize)]
struct Response<'a> {
    #[serde(borrow)]
    response: &'a RawValue,
}
#[derive(serde::Deserialize)]
struct Pushed<'a> {
    #[serde(borrow)]
    event: &'a RawValue,
}

struct Peer(BufReader<UnixStream>);
impl Peer {
    async fn read(&mut self) -> String {
        let mut line = String::new();
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.0.read_line(&mut line),
        );
        assert!(read.await.expect("a line in time").unwrap() > 0);
        line.trim_end().to_owned()
    }
    async fn write(&mut self, request: Value) {
        let line = format!("{request}\n");
        self.0.get_mut().write_all(line.as_bytes()).await.unwrap();
    }
    /// The text of the answer inside its record.
    async fn ask(&mut self, request: Value) -> String {
        self.write(request).await;
        let line = self.read().await;
        let record: Response<'_> = serde_json::from_str(&line).expect("a response");
        record.response.get().to_owned()
    }
    async fn call(&mut self, method: &str, params: Value) -> String {
        self.ask(json!({"id": "1", "op": "call", "method": method, "params": params}))
            .await
    }
    /// One event of each stream, in the order of their names: they come from
    /// independent tasks.
    async fn events(&mut self) -> Vec<(String, String)> {
        let mut events = Vec::new();
        for _ in STREAMS {
            let line = self.read().await;
            let event: Pushed<'_> = serde_json::from_str(&line).expect("an event");
            let stream = serde_json::from_str::<Value>(event.event.get()).unwrap()["stream"]
                .as_str()
                .unwrap()
                .to_owned();
            events.push((stream, line));
        }
        events.sort();
        events
    }
}

/// Calls whose parameters are refused before anything happens, or that only read or
/// write the temporary directory.
fn calls() -> Vec<(&'static str, &'static str, Value)> {
    let mut calls = Vec::new();
    // Refused whatever the method does: no request is a text or `null`.
    for method in METHODS {
        let decodes = [
            "theme.",
            "media.",
            "audio.",
            "brightness.",
            "battery.",
            "agenda.",
            "todos.",
            "locations.",
            "search.",
        ];
        if decodes.iter().any(|prefix| method.starts_with(prefix)) {
            calls.push((*method, "null", Value::Null));
            calls.push((*method, "text", json!("text")));
        }
    }
    calls.extend([
        ("activity.queryRange", "null", Value::Null),
        ("activity.queryRange", "text", json!("text")),
        ("activity.queryRange", "reversed", json!({"from_unix_ms": 2, "to_unix_ms": 1})),
        ("activity.queryRange", "missing", json!({"from_unix_ms": 2})),
        ("bar.snapshot", "full", json!({})),
        ("bar.snapshot", "null", Value::Null),
        ("bar.snapshot", "some", json!({"streams": ["media.changed", "timezone.changed"]})),
        ("bar.snapshot", "none", json!({"streams": []})),
        ("bar.snapshot", "unknown", json!({"streams": ["unknown.changed"]})),
        ("bar.snapshot", "number", json!({"streams": 5})),
        ("media.operation", "missing", json!({})),
        ("media.operation", "seek-without-offset", json!({"operation": "seek"})),
        ("media.operation", "select-without-player", json!({"operation": "select"})),
        ("media.operation", "set-mode-without-mode", json!({"operation": "set-mode", "player_id": "x"})),
        ("media.operation", "unknown-mode", json!({"operation": "set-mode", "player_id": "x", "mode": "loud"})),
        ("media.operation", "unknown-player", json!({"operation": "select", "player_id": "x"})),
        ("media.operation", "set-mode", json!({"operation": "set-mode", "player_id": "org.mpris.MediaPlayer2.example1", "mode": "tracks"})),
        ("media.operation", "cycle", json!({"operation": "cycle"})),
        ("media.operation", "automatic", json!({"operation": "automatic"})),
        ("audio.adjust", "missing", json!({})),
        ("audio.adjust", "range", json!({"delta_percent": 100_000})),
        ("audio.adjust", "no-provider", json!({"delta_percent": 5})),
        ("brightness.adjust", "missing", json!({})),
        ("brightness.set", "range", json!({"percent": 256})),
        ("battery.history", "unknown", json!({"unexpected": true})),
        ("battery.history", "hours", json!({"hours": 7})),
        ("battery.setThresholds", "missing", json!({})),
        ("battery.setThresholds", "reversed", json!({"battery_id": "BAT0", "start_percent": 80, "end_percent": 60})),
        ("battery.setProtection", "missing", json!({})),
        ("battery.setChargingInhibited", "missing", json!({})),
        ("battery.operation.start", "unknown", json!({"unexpected": true})),
        ("battery.operation.start", "method", json!({"method": "battery.history", "params": {}})),
        ("battery.operation.status", "unknown", json!({"unexpected": true})),
        ("battery.operation.status", "missing", json!({"operation_id": "x"})),
        ("battery.operation.cancel", "missing", json!({"operation_id": "x"})),
        ("theme.resolve", "colour", json!({"seed": "blue", "dark": true})),
        ("theme.configure", "configure", json!({"seed": "#6750a4", "dark": true})),
        ("todos.create", "missing", json!({})),
        ("todos.create", "empty", json!({"title": " "})),
        ("todos.complete", "unknown", json!({"id": "x"})),
        ("todos.delete", "unknown", json!({"id": "x"})),
        ("locations.search", "unknown", json!({"unexpected": true})),
        ("locations.search", "short", json!({"query": "x"})),
        ("locations.add", "unknown", json!({"unexpected": true})),
        ("locations.add", "place", json!({"place": {"name": "x"}, "revision": 1})),
        ("locations.add", "place-unknown", json!({"place": {"unexpected": 1}, "revision": 1})),
        ("locations.add", "invalid", json!({"place": {"name": "x", "timezone": "Nowhere/Example", "latitude": 1.0, "longitude": 1.0}, "revision": 1})),
        ("locations.add", "stale", json!({"place": {"name": "Porto", "timezone": "Europe/Lisbon", "latitude": 41.15, "longitude": -8.61}, "revision": 9})),
        ("locations.remove", "unknown", json!({"unexpected": true})),
        ("locations.remove", "home", json!({"id": "weather:home", "revision": 1})),
        ("agenda.list", "unknown", json!({"unexpected": true})),
        ("agenda.list", "empty", json!({})),
        ("agenda.get", "unknown", json!({"id": "x"})),
        ("agenda.get", "field", json!({"unexpected": true})),
        ("agenda.markers", "field", json!({"unexpected": true})),
        ("agenda.receipt", "unknown", json!({"request_id": "x"})),
        ("agenda.create", "kind", json!({"request_id": "x", "item": {"kind": "other", "title": "x"}})),
        ("agenda.schedule", "field", json!({"unexpected": true})),
        ("agenda.schedule", "date", json!({"mode": "date", "start_text": "2026-01-15", "end_text": "2026-01-16", "timezone": "Europe/Lisbon"})),
        ("agenda.schedule", "timed", json!({"mode": "timed", "start_text": "2026-01-15T09:00:00+00:00", "end_text": "2026-01-15T10:00:00+00:00", "timezone": "Europe/Lisbon"})),
        ("agenda.schedule", "invalid", json!({"mode": "date", "start_text": "x", "end_text": "", "timezone": "Europe/Lisbon"})),
        ("search.query", "early", json!({"owner": "example", "revision": 1, "generation": 9, "query": ""})),
        ("search.catalog", "catalog", json!({"owner": "example", "revision": 1, "items": [{"key": "a", "title": "Café", "score": 0.25}, {"key": "b", "title": "Beta", "score": 0.5}]})),
        ("search.catalog", "stale", json!({"owner": "example", "revision": 1, "items": []})),
        ("search.catalog", "field", json!({"owner": "example", "revision": 1, "items": [], "unexpected": 1})),
        ("search.query", "query", json!({"owner": "example", "revision": 1, "generation": 9, "query": "cafe"})),
        ("search.release", "release", json!({"owner": "example"})),
        ("notifications.setReading", "null", Value::Null),
        ("notifications.setReading", "reading", json!({"monitor": "eDP-1", "reading": true})),
        ("notifications.setSettings", "null", Value::Null),
        ("notifications.setSettings", "unknown", json!({"unexpected": true})),
        ("notifications.contextAction", "null", Value::Null),
        ("notifications.contextAction", "missing", json!({"id": 1, "created_unix_ms": 1, "updated_unix_ms": 1, "key": "copy-code"})),
        ("notifications.snoozeSharing", "null", Value::Null),
        ("notifications.snoozeSharing", "stale", json!({"generation": 9, "minutes": 15})),
        ("notifications.snoozeSharing", "until-it-ends", json!({"generation": 1, "minutes": 0})),
        ("notifications.setSettings", "settings", json!({"countdown": true, "code_expiry_seconds": 60, "history_days": 30})),
        ("media.unknown", "unsupported", json!({})),
    ]);
    calls
}

async fn daemon(
    state: &StateStore,
    directory: &std::path::Path,
    engine: Arc<NotificationEngine>,
) -> BarDaemon {
    let api = ApiService::new(
        state.clone(),
        ActivityService::in_dir(state.clone(), directory).await,
        NotificationService::native(engine),
        MediaService::default(),
        crate::brightness::BrightnessService::new(state.clone()),
    );
    BarDaemon::new(api, state.clone())
}

async fn socket(lines: &mut Lines) {
    let directory = tempfile::tempdir().unwrap();
    let state = StateStore::default();
    let engine = NotificationEngine::new(state.clone()).await;
    engine.observe_sharing(Some(true)).await;
    let daemon = daemon(&state, directory.path(), engine).await;
    let sample = full();
    let shown_activity = json!(crate::model::ActivityState::default());
    publish(&state, sample.clone()).await;

    // Without an owner, and with text that is no JSON: only D-Bus callers can.
    for (method, label, params) in [
        ("media.operation", "no-json", "{"),
        ("search.query", "no-owner", "{}"),
        ("search.query", "no-json", "{"),
        ("battery.operation.start", "no-owner", "{}"),
    ] {
        let text = daemon.call_owned(method, params, None).await;
        lines.message(Some(method), label, &text);
    }

    let socket = TestSocket::serve(Arc::new(TextService(Served(daemon)))).await;
    let mut peer = Peer(socket.connect().await);
    for (method, label, params) in calls() {
        lines.add(
            &format!("request {method}"),
            &format!("socket.{label}"),
            &params.to_string(),
        );
        let text = peer.call(method, params).await;
        lines.message(Some(method), &format!("socket.{label}"), &text);
    }

    // An operation of the battery whose parameters are refused by the operation itself.
    let method = "battery.operation.start";
    let params = json!({"method": "battery.setThresholds", "params": null});
    lines.add(
        &format!("request {method}"),
        "socket.start",
        &params.to_string(),
    );
    let text = peer.call(method, params).await;
    let started: Value = serde_json::from_str(&text).unwrap();
    let id = started["data"]["operation"]["id"].as_str().unwrap();
    lines
        .aliases
        .push((id.into(), "battery-operation-example".into()));
    lines.message(Some(method), "socket.start", &text);
    let finished = loop {
        let method = "battery.operation.status";
        let text = peer.call(method, json!({"operation_id": id})).await;
        if text.contains(r#""state":"finished""#) {
            break text;
        }
        tokio::task::yield_now().await;
    };
    lines.message(
        Some("battery.operation.status"),
        "socket.finished",
        &finished,
    );

    agenda(lines, &mut peer).await;

    // The whole activity is part of these answers, and its clocks follow the time.
    for (method, params) in [
        (
            "locations.add",
            json!({"place": {"name": "Porto", "country": "Portugal", "region": "Norte", "timezone": "Europe/Lisbon", "latitude": 41.15, "longitude": -8.61}, "revision": 1}),
        ),
        ("locations.remove", json!({"id": "city", "revision": 2})),
    ] {
        let mut params = params;
        if let Some((id, _)) = lines.aliases.iter().find(|(_, to)| to == "city:example") {
            params["id"] = json!(id);
        }
        let mut reply: Value =
            serde_json::from_str(&peer.call(method, params.clone()).await).unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        let id = reply["data"]["id"].as_str().unwrap().to_owned();
        if method == "locations.add" {
            lines.aliases.push((id, "city:example".into()));
        }
        assert!(reply["data"]["activity"]["locations"].is_array());
        reply["data"]["activity"] = shown_activity.clone();
        reply["data"]["snapshot"]["activity"] = shown_activity.clone();
        lines.add(
            &format!("request {method}"),
            "socket.done",
            &params.to_string(),
        );
        lines.message(Some(method), "socket.done", &reply.to_string());
    }
    socket.shutdown().await;
}

/// The agenda, in the temporary directory: its identifiers and times are its own.
async fn agenda(lines: &mut Lines, peer: &mut Peer) {
    let schedule = json!({"mode": "timed", "start_date": null, "end_date": null,
        "start_unix_ms": 1_768_464_000_000_i64, "end_unix_ms": 1_768_467_600_000_i64,
        "timezone": "Europe/Lisbon"});
    let links = json!([{"id": "link", "label": "Notes", "url": "https://notes.example/1"}]);
    let steps = [
        (
            "agenda.create",
            "task",
            json!({"request_id": "task-1", "item": {"kind": "task", "title": "Write release", "notes": "Example", "links": links, "schedule": schedule, "task": {"priority": 7, "status": "open", "checklist": [{"id": "step", "text": "Run tests", "checked": false}]}}}),
        ),
        (
            "agenda.create",
            "event",
            json!({"request_id": "event-1", "item": {"kind": "event", "title": "Unscheduled event", "event": {"location": "Room 1", "people": ["Example"], "status": "confirmed"}}}),
        ),
        ("agenda.get", "task", json!({"id": "task"})),
        ("agenda.receipt", "task", json!({"request_id": "task-1"})),
        (
            "agenda.list",
            "all",
            json!({"query": "", "day": null, "cursor": null, "limit": 10}),
        ),
        (
            "agenda.list",
            "query",
            json!({"query": "release", "limit": 1}),
        ),
        (
            "agenda.markers",
            "markers",
            json!({"from_date": "2026-01-01", "to_date": "2026-01-31"}),
        ),
        (
            "agenda.patch",
            "patch",
            json!({"request_id": "patch-1", "id": "task", "expected_revision": 1, "patch": {"title": "Release", "task": {"priority": 1, "completed": false, "status": "", "checklist": []}}}),
        ),
        (
            "agenda.patch",
            "stale",
            json!({"request_id": "patch-2", "id": "task", "expected_revision": 1, "patch": {"title": "Lost"}}),
        ),
        (
            "agenda.delete",
            "delete",
            json!({"request_id": "delete-1", "id": "task", "expected_revision": 2}),
        ),
        (
            "agenda.receipt",
            "deleted",
            json!({"request_id": "delete-1"}),
        ),
        (
            "todos.create",
            "create",
            json!({"title": "Plan", "due_date": "2026-01-15", "priority": 2}),
        ),
    ];
    let mut task = String::new();
    for (method, label, mut params) in steps {
        lines.add(
            &format!("request {method}"),
            &format!("agenda.{label}"),
            &params.to_string(),
        );
        if params["id"] == "task" {
            params["id"] = json!(task);
        }
        let text = peer.call(method, params).await;
        let reply: Value = serde_json::from_str(&text).unwrap();
        for item in [&reply["data"]["item"], &reply["data"]["todo"]] {
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            if !lines.aliases.iter().any(|(from, _)| from == id) {
                lines.aliases.push((id.into(), format!("item-{label}")));
            }
            if label == "task" {
                task = id.into();
            }
            for key in ["created_unix_ms", "modified_unix_ms"] {
                if let Some(time) = item[key].as_i64() {
                    lines.aliases.push((time.to_string(), NOW_MS.to_string()));
                }
            }
        }
        lines.message(Some(method), &format!("agenda.{label}"), &text);
    }
}

async fn subscriptions(lines: &mut Lines) {
    let directory = tempfile::tempdir().unwrap();
    let state = StateStore::default();
    let engine = NotificationEngine::new(state.clone()).await;
    let daemon = daemon(&state, directory.path(), engine).await;
    let sample = full();
    publish(&state, sample.clone()).await;
    let socket = TestSocket::serve(Arc::new(TextService(Served(daemon)))).await;
    let mut peer = Peer(socket.connect().await);

    peer.write(json!({"id": "1", "op": "subscribe", "streams": STREAMS}))
        .await;
    let mut events = Vec::new();
    let answer = loop {
        let line = peer.read().await;
        if line.contains(r#""kind":"response""#) {
            break line;
        }
        events.push(line);
    };
    assert!(events.is_empty(), "an event before its subscription");
    let record: Response<'_> = serde_json::from_str(&answer).unwrap();
    let reply: Value = serde_json::from_str(record.response.get()).unwrap();
    let id = reply["data"]["subscription"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    lines
        .aliases
        .push((id.clone(), "subscription-example".into()));
    // Once with the record around them; from there on, only what is inside.
    lines.add("record", "subscribed", &answer);
    lines.message(Some("subscribe"), "socket", record.response.get());
    let mut push = |label: &str, events: Vec<(String, String)>| {
        for (stream, line) in events {
            if stream == stream::MEDIA {
                lines.add("record", label, &line);
            }
            let event: Pushed<'_> = serde_json::from_str(&line).unwrap();
            lines.message(None, &format!("socket.{label}"), event.event.get());
        }
    };
    push("full", peer.events().await);
    let empty = BarSnapshot {
        // Equal state is not published again.
        theme: crate::theme::scheme(material_colors::color::Argb::from_u32(0xff008577), false),
        ..Default::default()
    };
    publish(&state, empty).await;
    push("empty", peer.events().await);

    let text = peer
        .ask(json!({"id": "2", "op": "cancel", "request_id": id}))
        .await;
    lines.message(Some("cancel"), "socket", &text);
    let text = peer
        .ask(json!({"id": "3", "op": "cancel", "request_id": "unknown"}))
        .await;
    lines.message(Some("cancel"), "socket.unknown", &text);
    let text = peer
        .ask(json!({"id": "4", "op": "subscribe", "streams": ["unknown.changed"]}))
        .await;
    lines.message(Some("subscribe"), "socket.unsupported", &text);
    socket.shutdown().await;
}

/// The answers about the location come from a service of the system. What it was asked
/// and what it answers is text; nothing here asks it.
fn location(lines: &mut Lines, control: &LocationControl) {
    for method in [
        "location.status",
        "location.setManual",
        "location.returnToAutomatic",
        "location.detect",
        "location.resume",
    ] {
        let reply = api::success(json!({"location_control": control}));
        lines.message(Some(method), "control", &reply.to_string());
        if method == "location.status" {
            lines.add(&format!("request {method}"), "empty", "{}");
            continue;
        }
        let place = &control.effective_place;
        for (label, params) in [
            ("null", Value::Null),
            ("unknown", json!({"unexpected": true})),
            (
                "empty",
                json!({"request_id": "example", "revision": 7, "place": null}),
            ),
            (
                "place",
                json!({"request_id": "example", "revision": 7, "place": place}),
            ),
        ] {
            lines.add(&format!("request {method}"), label, &params.to_string());
            use bar_api::activity::Request::{
                DetectLocation, ResumeLocation, ReturnToAutomaticLocation, SetManualLocation,
            };
            let refusal = match bar_api::activity::Request::decode(method, params) {
                Ok(
                    SetManualLocation(request)
                    | ReturnToAutomaticLocation(request)
                    | DetectLocation(request)
                    | ResumeLocation(request),
                ) => {
                    let method = bar_api::activity::Method::parse(method).unwrap();
                    match crate::timezone::control_request(method, request) {
                        // What the service is asked is no message of the socket, but it
                        // has to stay the same too.
                        Ok(asked) => {
                            lines.add(&format!("asked {}", method.name()), label, &asked);
                            continue;
                        }
                        Err(error) => api::error("location-error", error.to_string()),
                    }
                }
                Ok(other) => panic!("{other:?}"),
                Err(error) => protocol::refuse(method, error),
            };
            lines.message(Some(method), label, &refusal.to_string());
        }
    }
    let places = json!({"places": [control.effective_place]});
    lines.message(
        Some("locations.search"),
        "found",
        &api::success(places).to_string(),
    );
}

/// The displays with everything set: two screens of a desk and the laptop between them.
/// The fixtures of `protocol` have the plain cases.
fn display_state() -> crate::display_policy::DisplayPolicyState {
    let identity = json!({"make": "Example", "model": "Desk 27", "serial": "DESK-1", "description": "Example Desk 27"});
    let laptop = json!({
        "name": "eDP-1", "mode": "1920x1200@60.00Hz", "x": 0, "y": 0, "scale": 1.25, "transform": 0,
        "enabled": true, "mirror_of": "", "match_connector": true, "advanced": {},
    });
    let desk = json!({
        "name": "DP-1", "mode": "3840x2160@120.00Hz", "x": 1536, "y": -40, "scale": 1.5, "transform": 1,
        "enabled": true, "mirror_of": "", "identity": identity,
        "relative": {"reference": "eDP-1", "side": "right", "alignment": "center", "gap": 8},
        "match_connector": false,
        "advanced": {"vrr": true, "bit_depth": 10, "color": "hdr", "sdr_brightness": 1.2, "sdr_saturation": 0.9},
    });
    let mirror = json!({
        "name": "HDMI-A-1", "mode": "1920x1080@60.00Hz", "x": 0, "y": 0, "scale": 1.0, "transform": 0,
        "enabled": true, "mirror_of": "eDP-1", "match_connector": false, "advanced": {},
    });
    let all = json!({"outputs": [laptop, desk, mirror]});
    let one = json!({"outputs": [laptop]});
    let state = json!({
        "available": true, "baseline": "baseline-desk", "policy": {"prefer_external": false},
        "status": "layout-preview", "docking_state": "failed", "error": "Layout rollback failed",
        "outputs": [
            {
                "id": 0, "name": "eDP-1", "make": "Example", "model": "Panel 14", "serial": "",
                "width": 1920, "height": 1200, "disabled": false, "focused": true, "scale": 1.25,
                "refreshRate": 60.0, "availableModes": ["1920x1200@60.00Hz", "not-a-mode"],
                "mirrorOf": "none", "currentFormat": "XRGB8888",
            },
            {
                "id": 1, "name": "DP-1", "description": "Example Desk 27", "make": "Example",
                "model": "Desk 27", "serial": "DESK-1", "width": 3840, "height": 2160, "disabled": false,
                "scale": 1.5, "refreshRate": 119.88, "x": 1536, "y": -40, "transform": 1,
                "availableModes": ["3840x2160@119.88Hz", "3840x2160@60.00Hz", "2560x1440@120.00Hz"],
                "mirrorOf": "none", "vrr": true, "currentFormat": "XRGB2101010",
                "colorManagementPreset": "hdr", "sdrBrightness": 1.2, "sdrSaturation": 0.9,
                "hardwareDetails": {"hdr": true, "bt2020": true, "chroma": true, "vrrCapable": true},
            },
            {
                "id": 2, "name": "HDMI-A-1", "width": 1920, "height": 1080, "disabled": false,
                "scale": 1.0, "refreshRate": 60.0, "availableModes": ["1920x1080@60.00Hz"], "mirrorOf": 0,
                "hardwareDetails": {"hdr": false, "vrrCapable": false},
            },
            {
                "id": 3, "name": "WL-1", "width": 1280, "height": 720, "disabled": true, "scale": 1.0,
                "refreshRate": 60.0, "mirrorOf": -1,
            },
        ],
        "layout": {
            "profiles": {
                "items": [
                    {"name": "Desk", "layout": all, "required": ["DP-1"], "priority": 10, "plugged": true, "lid_closed": false},
                    {"name": "Travel", "layout": one, "required": [], "priority": -1, "plugged": null, "lid_closed": null},
                ],
                "automatic": true, "active": "Desk", "fallback": "Travel", "revision": 4,
                "attempted": "Desk", "error": "Example",
            },
            "manual_enablement": true, "saved": all,
            "trial": {
                "profile": "Desk", "automatic": true, "id": "trial-desk", "expires_at": 2_147_483_647,
                "proposed": all, "previous": one,
            },
        },
        "focus": {
            "available": true, "values": {"cursor:no_warps": true, "input:follow_mouse": 2},
            "saved": {"cursor:no_warps": true}, "error": "Example",
        },
        "configured_outputs": [laptop, desk],
        "profile_context": {"plugged": true, "lid_closed": false},
        "profile_reason": "Matched: Desk (priority 10, 1 required displays)",
        "profile_bindings": {"DP-1": "DP-1", "eDP-1": "eDP-1"},
    });
    serde_json::from_value(state).unwrap()
}

fn changed_displays(state: crate::display_policy::DisplayPolicyState) -> Value {
    api::success(json!({"display_policy": crate::display_policy::published(state)}))
}

/// No method about displays is called with parameters it accepts: it would change the
/// screens. So the requests are only read.
async fn displays(lines: &mut Lines) {
    use crate::display_policy::enabled;
    use bar_api::displays::{layout::Preview, profiles::Request};

    let refused = |error: serde_json::Error| api::error("display-layout-failed", error.to_string());

    let state = StateStore::default();
    let mut changes = state.subscribe();
    state.update_display_policy(display_state()).await;
    let change = changes.try_recv().unwrap();
    let event = protocol::read_wire::Event::changed("subscription-example", change).into_value();
    lines.message(None, "desk", &event.to_string());
    let saved = changed_displays(display_state());
    lines.message(Some("displayProfiles.set"), "desk", &saved.to_string());

    let method = "displayProfiles.set";
    for (label, params) in [
        ("capture", json!({"operation": "capture", "name": "Desk"})),
        (
            "update",
            json!({"operation": "update", "name": "Desk", "renamed": "Office", "required": ["DP-1"], "priority": 5, "plugged": true, "lid_closed": null}),
        ),
        ("remove", json!({"operation": "remove", "name": "Desk"})),
        (
            "automatic",
            json!({"operation": "automatic", "enabled": true}),
        ),
        (
            "fallback",
            json!({"operation": "fallback", "name": "Travel"}),
        ),
        (
            "no-fallback",
            json!({"operation": "fallback", "name": null}),
        ),
        ("preview", json!({"operation": "preview", "name": "Desk"})),
        ("null", Value::Null),
        ("unknown", json!({"operation": "unknown"})),
        (
            "field",
            json!({"operation": "remove", "name": "Desk", "unknown": true}),
        ),
        ("missing", json!({"operation": "automatic"})),
    ] {
        lines.add(&format!("request {method}"), label, &params.to_string());
        if let Err(error) = serde_json::from_value::<Request>(params) {
            let refusal = refused(error);
            lines.message(Some(method), label, &refusal.to_string());
        }
    }
    let method = "displayLayout.preview";
    // As a form has it: numbers as text, and what the daemon said about the display.
    let draft = |field: &str, value: Value| {
        let mut output = json!({
            "name": "DP-1", "mode": "3840x2160@120.00Hz", "x": "1536", "y": " -40 ", "scale": "1.5",
            "transform": 1, "enabled": true, "mirror_of": "", "match_connector": true,
            "relative": {"reference": "eDP-1", "side": "above", "alignment": "start", "gap": 0},
            "advanced": {"vrr": false, "bit_depth": 8, "color": "srgb"},
            "modes": [], "internal": false, "width": 3840, "height": 2160,
        });
        output[field] = value;
        json!({"baseline": "baseline-desk", "outputs": [output]})
    };
    for (label, params) in [
        ("draft", draft("enabled", json!(true))),
        ("null", Value::Null),
        ("empty", json!({"baseline": "baseline-desk", "outputs": []})),
        ("fraction", draft("x", json!(0.5))),
        ("word", draft("scale", json!("large"))),
        ("field", draft("unknown", json!(true))),
        (
            "side",
            draft(
                "relative",
                json!({"reference": "eDP-1", "side": "under", "alignment": "start", "gap": 0}),
            ),
        ),
        ("advanced", draft("advanced", json!({"unknown": true}))),
    ] {
        lines.add(&format!("request {method}"), label, &params.to_string());
        if let Err(error) = serde_json::from_value::<Preview>(params) {
            let refusal = refused(error);
            lines.message(Some(method), label, &refusal.to_string());
        }
    }

    // Where displays are not managed, the parameters are not looked at; except by one.
    assert!(!enabled());
    let api = ApiService::new(
        state.clone(),
        None,
        NotificationService::remote(),
        MediaService::default(),
        crate::brightness::BrightnessService::new(state),
    );
    for method in METHODS.iter().filter(|name| name.starts_with("display")) {
        let refusal = api.dispatch(method, Value::Null).await;
        lines.message(Some(method), "unmanaged", &refusal.to_string());
    }
    let refusal = api
        .dispatch("displayPolicy.set", json!({"prefer_external": true}))
        .await;
    lines.message(
        Some("displayPolicy.set"),
        "unmanaged-valid",
        &refusal.to_string(),
    );
}

fn is_forwarded(method: &str) -> bool {
    method.starts_with("updates.") && method != "updates.refresh"
}

async fn messages() -> Vec<(String, String)> {
    let mut lines = Lines::new();
    let registry = protocol::registry();
    for (key, kind) in [
        ("methods", "registry method"),
        ("streams", "registry stream"),
    ] {
        for entry in registry[key].as_array().unwrap() {
            lines.add(kind, entry["name"].as_str().unwrap(), &entry.to_string());
        }
    }
    socket(&mut lines).await;
    subscriptions(&mut lines).await;
    location(
        &mut lines,
        full().timezone.location_control.as_ref().unwrap(),
    );
    // One writes to the clipboard, one to the settings of the displays. The rest is
    // done by the update daemon, and the answers belong to its own protocol.
    let copied = api::success(json!({"copied": true}));
    lines.message(
        Some("notifications.contextAction"),
        "copied",
        &copied.to_string(),
    );
    let saved = changed_displays(full().display_policy);
    lines.message(Some("displayProfiles.set"), "saved", &saved.to_string());
    for method in METHODS.iter().filter(|name| is_forwarded(name)) {
        let refusal = api::error("update-service-unavailable", "Example");
        lines.message(Some(method), "unavailable", &refusal.to_string());
    }
    for (name, fixture) in [
        ("read", protocol::read_contract_fixture().await.unwrap()),
        ("control", protocol::control_contract_fixture()),
        ("sleep", protocol::sleep_contract_fixture().await),
        ("display", protocol::display_contract_fixture().await),
        (
            "notification",
            protocol::notification_contract_fixture().await,
        ),
        (
            "session",
            protocol::session_control_contract_fixture().await,
        ),
        ("battery", protocol::battery_contract_fixture().await),
        ("activity", protocol::activity_contract_fixture().await),
        ("query", protocol::query_contract_fixture().await),
    ] {
        let mut fixture = fixture;
        if name != "read"
            && let Some(fields) = fixture.as_object_mut()
        {
            // Each repeats the whole state for one subject; its events have it too.
            fields.remove("snapshot");
            fields.remove("snapshots");
        }
        lines.fixture(None, name, &fixture);
    }
    displays(&mut lines).await;
    lines.all
}

/// The daemon changes messages after `bar-api` sorted them, and leaves the order to
/// `serde_json`. So it must never be built with the feature `preserve_order`, which GPUI
/// turns on for every package in the same call.
#[test]
fn the_daemon_is_built_without_preserve_order() {
    let sorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(sorted, r#"{"a":2,"b":1}"#, "preserve_order is on");
}

#[tokio::test]
async fn every_message_keeps_its_exact_text() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../api/bar/test_support/wire-v2.txt"
    );
    let ours: String = messages()
        .await
        .iter()
        .map(|(name, text)| format!("{name}\t{text}\n"))
        .collect();
    if std::env::var_os("BAR_API_WRITE_WIRE_TEXT").is_some() {
        std::fs::write(path, ours).unwrap();
        return;
    }
    let frozen = std::fs::read_to_string(path).unwrap();
    for (ours, frozen) in ours.lines().zip(frozen.lines()) {
        assert_eq!(ours, frozen);
    }
    assert_eq!(ours.lines().count(), frozen.lines().count());
    // Every method is answered and every stream speaks somewhere in the text.
    for method in METHODS {
        let kind = if is_forwarded(method) {
            "refusal"
        } else {
            "reply"
        };
        assert!(frozen.contains(&format!("\n{kind} {method} ")), "{method}");
    }
    for stream in STREAMS {
        assert!(frozen.contains(&format!("\nevent {stream} ")), "{stream}");
    }
}

/// Every typed method, at each daemon that its declaration names. One that takes any
/// parameters acts when it is sent, such as `powerSleep.suspend`; for these it is only
/// looked up who would serve them.
#[tokio::test]
async fn a_daemon_answers_every_method_that_its_types_give_it() {
    use crate::{api::Route, component::Component};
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
        let mut peer = Peer(socket.connect().await);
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
                let reply = peer.call(method, unreadable.clone()).await;
                let reply: Value = serde_json::from_str(&reply).unwrap();
                assert_eq!(reply["ok"], false, "{method}: {reply}");
                let unsupported = reply["error"]["code"] == "unsupported-method";
                assert_eq!(unsupported, !named, "{method}: {reply}");
            }
        }
        drop(peer);
        socket.shutdown().await;
    }
}
