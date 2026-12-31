//! The exact text of the daemon's messages, as they come off its own socket and bus.
//!
//! The contract tests compare JSON values, which does not show the order of the keys or
//! how numbers are written. This one drives a real service on a private bus, with the
//! made-up NetworkManager of the other tests, and compares every message with
//! `nm_api::fixtures::FROZEN_TEXT`: a name, a tab and the text. The messages that this
//! NetworkManager cannot bring about come from the contract fixtures. Only what differs
//! from run to run is replaced, see [`steady`].
//!
//! The file has a part for each test here, below a line with its name.
//! `NM_WIRE_RECORD=<directory>` writes what was sent there instead of comparing it.
use super::{Context, FakeNm, Outcome, Result, Rig, TestBus, Value, isolated, json, until};
use crate::protocol::Method;
use crate::test_support::workflows::DEVICE;
use nm_api::{fixtures::FROZEN_TEXT as FROZEN, registry::STREAMS};
use serde_json::value::RawValue;
use shelllist_daemon_core::ServerMessage;
use std::{collections::VecDeque, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

mod refusals;

const PROFILE: &str = "/org/freedesktop/NetworkManager/Settings/1";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const AP: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";

/// Numbers that a clock decides. Everything else has to be the same in every run.
const CLOCK: &[&str] = &[
    "age_ms",
    "at_ms",
    "duration_ms",
    "elapsed_ms",
    "expires_at_ms",
    "last_seen_age_ms",
    "sampled_at_ms",
    "timeout_ms",
    "updated_at_ms",
];

/// Replaces random identities by the order in which they appear in the text, and the
/// numbers of a clock by a fixed one.
fn steady(text: &str) -> String {
    fn identity(text: &str) -> Option<&str> {
        let mut at = 0;
        for count in [8, 4, 4, 4, 12] {
            let part = text.get(at..at + count)?;
            part.bytes()
                .all(|byte| byte.is_ascii_hexdigit())
                .then_some(())?;
            at += count;
            if count != 12 {
                text[at..].starts_with('-').then_some(())?;
                at += 1;
            }
        }
        text.get(..at)
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut result = String::new();
    let mut at = 0;
    'text: while at < text.len() {
        let rest = &text[at..];
        // The identity of the private bus.
        let hex = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        if hex == 32 {
            result += &"0".repeat(hex);
            at += hex;
            continue;
        }
        if let Some(found) = identity(rest) {
            let place = seen.iter().position(|it| *it == found).unwrap_or_else(|| {
                seen.push(found);
                seen.len() - 1
            }) + 1;
            result += &format!("00000000-0000-4000-8000-{place:012}");
            at += found.len();
            continue;
        }
        // The version of a profile covers its random UUID.
        let version = r#"version":""#;
        if let Some(value) = rest.strip_prefix(version) {
            let hex = value.bytes().take_while(u8::is_ascii_hexdigit).count();
            if hex == 16 {
                result += &format!("{version}{}", "0".repeat(hex));
                at += version.len() + hex;
                continue;
            }
        }
        // The interval of a sample is the time since the last one, not the one asked for.
        let sampled = text
            .contains(r#""event":"sample""#)
            .then_some(&"interval_ms");
        for key in CLOCK.iter().chain(sampled) {
            let Some(number) = rest
                .strip_prefix('"')
                .and_then(|rest| rest.strip_prefix(key))
                .and_then(|rest| rest.strip_prefix("\":"))
            else {
                continue;
            };
            let digits = number.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 {
                result += &format!("\"{key}\":1762000000000");
                at += key.len() + 3 + digits;
                continue 'text;
            }
        }
        let next = rest.chars().next().unwrap();
        result.push(next);
        at += next.len_utf8();
    }
    result
}

/// The name of each message and its text.
type Sent = Vec<(String, String)>;

struct Recorder {
    started: Option<String>,
    io: BufReader<UnixStream>,
    waiting: VecDeque<Box<RawValue>>,
    sent: Sent,
}
impl Recorder {
    fn new(rig: &Rig) -> Result<Self> {
        let path = rig.directory.join("nm-daemon.sock");
        let io = tokio::runtime::Handle::current().block_on(UnixStream::connect(path))?;
        Ok(Self {
            started: None,
            io: BufReader::new(io),
            waiting: VecDeque::new(),
            sent: Vec::new(),
        })
    }
    fn line(&mut self, name: &str) -> Result<ServerMessage> {
        let mut line = String::new();
        let read = tokio::runtime::Handle::current().block_on(async {
            tokio::time::timeout(Duration::from_secs(10), self.io.read_line(&mut line)).await
        });
        let count = read.with_context(|| format!("{name} never came"))??;
        anyhow::ensure!(count > 0, "{name}: the daemon hung up");
        Ok(ServerMessage::parse(&line)?)
    }
    /// Waits until the daemon has forgotten the operation it started last: its end is
    /// announced a moment before it makes room for the next.
    fn settle(&mut self, rig: &Rig) {
        let ids: Vec<_> = self.started.take().into_iter().collect();
        let waiting = rig.runtime.wait_for_tasks(&ids, Duration::from_secs(5));
        assert!(waiting.is_empty(), "{waiting:?} did not end");
        self.waiting.clear();
    }
    fn keep(&mut self, name: &str, text: &str) -> Value {
        self.sent.push((name.into(), steady(text)));
        serde_json::from_str(text).unwrap()
    }
    fn send(&mut self, request: &Value) -> Result<Box<RawValue>> {
        self.send_line(&request.to_string())
    }
    fn send_line(&mut self, request: &str) -> Result<Box<RawValue>> {
        tokio::runtime::Handle::current().block_on(
            self.io
                .get_mut()
                .write_all(format!("{request}\n").as_bytes()),
        )?;
        loop {
            match self.line(&format!("the reply to {request}"))? {
                ServerMessage::Response { result, .. } => {
                    let reply = result.map_err(|error| anyhow::anyhow!("{error:?}"))?;
                    let value: Value = serde_json::from_str(reply.get())?;
                    let result = &value["data"]["result"];
                    if result["status"] == "started" {
                        self.started = result["request_id"].as_str().map(str::to_owned);
                    }
                    return Ok(reply);
                }
                ServerMessage::Event { event, .. } => self.waiting.push_back(event),
                other => anyhow::bail!("{other:?}"),
            }
        }
    }
    /// `name` is a method, and what is special about this call of it.
    fn call(&mut self, name: &str, params: Value) -> Result<Value> {
        let method = name.split(' ').next().unwrap();
        let reply =
            self.send(&json!({"op":"call", "id":"call", "method":method, "params":params}))?;
        let ok = serde_json::from_str::<Value>(reply.get())?["ok"] == true;
        let kind = if ok { "reply" } else { "refusal" };
        Ok(self.keep(&format!("{kind} {name}"), reply.get()))
    }
    /// Calls without keeping the text.
    fn quietly(&mut self, method: &str, params: Value) -> Result<Value> {
        let reply =
            self.send(&json!({"op":"call", "id":"call", "method":method, "params":params}))?;
        Ok(serde_json::from_str(reply.get())?)
    }
    fn operation(&mut self, name: &str, request: Value) -> Result<Value> {
        let reply = self.send(&request)?;
        Ok(self.keep(name, reply.get()))
    }
    /// Keeps the next event of this stream and name, which are the first two words.
    fn event(&mut self, name: &str) -> Result<Value> {
        let text = self.hear(name)?;
        Ok(self.keep(&format!("event {name}"), text.get()))
    }
    /// The next event of this stream and name; others wait.
    fn hear(&mut self, name: &str) -> Result<Box<RawValue>> {
        let mut words = name.split(' ');
        let (stream, event) = (words.next().unwrap(), words.next().unwrap());
        loop {
            let found = self.waiting.iter().position(|text| {
                let value: Value = serde_json::from_str(text.get()).unwrap();
                value["stream"] == stream && value["event"] == event
            });
            if let Some(text) = found.and_then(|at| self.waiting.remove(at)) {
                return Ok(text);
            }
            let next = self.line(name);
            match next
                .with_context(|| format!("after {:#?}", (&self.sent.last(), &self.waiting)))?
            {
                ServerMessage::Event { event, .. } => self.waiting.push_back(event),
                other => anyhow::bail!("{name}: {other:?}"),
            }
        }
    }
    fn events(&mut self, stream: &str, note: &str, names: &[&str]) -> Result<()> {
        for name in names {
            self.event(format!("{stream} {name} {note}").trim_end())
                .with_context(|| format!("{stream} {name} {note}"))?;
        }
        Ok(())
    }
}

/// What the daemon says of itself, one line for each method and stream, so that a new
/// one adds lines and changes none.
fn registry(lines: &mut Sent) -> Result<()> {
    let registry = crate::protocol::contract_registry();
    for (kind, key) in [("method", "methods"), ("stream", "streams")] {
        for entry in registry[key].as_array().unwrap() {
            let name = entry["name"].as_str().unwrap();
            lines.push((format!("registry {kind} {name}"), entry.to_string()));
        }
    }
    let mut kind = "method";
    for row in crate::protocol::markdown_reference().lines() {
        if row == "### Stream registry" {
            kind = "stream";
        }
        let name = row
            .strip_prefix("| `")
            .and_then(|row| row.split('`').next());
        if let Some(name) = name {
            lines.push((format!("registry reference {kind} {name}"), row.to_owned()));
        }
    }
    Ok(())
}

/// The contract fixtures as the messages they stand for.
fn fixtures(lines: &mut Sent) -> Result<()> {
    let bodies = crate::contract::method_contract_fixtures();
    let shell = serde_json::to_value(crate::contract::shelllist_contract_fixture())?;
    for (method, names) in [
        (
            "wifi.networks",
            &[
                "wifi-networks.saved",
                "wifi-networks.password-required",
                "wifi-networks.enterprise-required",
            ][..],
        ),
        ("wifi.band.status", &["wifi-band.status"]),
        ("wifi.band.set", &["wifi-band.set"]),
        ("wifi.saved", &["wifi-saved.profiles"]),
        (
            "wifi.status",
            &["wifi-status.active", "wifi-status.inactive"],
        ),
        ("wifi.setEnabled", &["wifi-set-enabled.success"]),
        ("radio.setWwanEnabled", &["radio-set-wwan-enabled.success"]),
        (
            "radio.setAirplaneMode",
            &["radio-set-airplane-mode.success"],
        ),
        ("wifi.disconnect", &["wifi-disconnect.success"]),
        (
            "wifi.profile.operation",
            &[
                "wifi-profile.details",
                "wifi-profile.update",
                "wifi-profile.set-casting",
                "wifi-profile.reveal-secret",
                "wifi-profile.forget",
                "wifi-profile.share",
            ],
        ),
        ("wifi.secret.capabilities", &["wifi-secret.capabilities"]),
        ("wifi.secret.provide", &["wifi-secret.provide"]),
        ("wifi.qr.parse", &["wifi-qr.parse", "wifi-qr.parse-open"]),
        ("wifi.qr.render", &["wifi-qr.render"]),
        ("wifi.qr.connect", &["wifi-qr.connect"]),
        ("discovery.services", &["discovery-services.cast"]),
        ("network.connectivity", &["network-connectivity.full"]),
        ("network.inventory", &["network-inventory.snapshot"]),
        ("network.devices", &["network-devices.list"]),
        ("network.connections", &["network-connections.list"]),
        ("network.status", &["network-status.connected"]),
        (
            "network.activateProfile",
            &["network-activate-profile.started"],
        ),
        ("network.deactivate", &["network-deactivate.success"]),
        ("network.statistics.watch", &["network-statistics.watch"]),
        ("network.portalPrepare", &["portal.prepare"]),
        ("network.portalClaim", &["portal.claim"]),
        ("network.portalComplete", &["portal.complete"]),
        ("operation.status", &["operation.status"]),
        ("vpn.list", &["vpn.list"]),
        ("vpn.status", &["vpn.status-connected", "vpn.status-idle"]),
        ("vpn.connect", &["vpn.connect"]),
        ("vpn.disconnect", &["vpn.disconnect"]),
        (
            "hotspot.capabilities",
            &["hotspot.capabilities", "hotspot.capabilities-unsupported"],
        ),
        (
            "hotspot.status",
            &["hotspot.status-active", "hotspot.status-inactive"],
        ),
        ("hotspot.start", &["hotspot.start"]),
        ("hotspot.stop", &["hotspot.stop"]),
    ] {
        for name in names {
            let body = &bodies[*name];
            assert!(body.is_object(), "{name}");
            let reply = shelllist_daemon_core::success(crate::output::API, body.clone());
            lines.push((format!("reply {method} fixture {name}"), reply.to_string()));
        }
    }
    lines.push((
        "refusal wifi.profile.operation fixture wifi-profile.update-conflict".into(),
        bodies["wifi-profile.update-conflict"].to_string(),
    ));
    let mut event = |note: &str, event: &Value| {
        let (stream, name) = (&event["stream"], &event["event"]);
        let (stream, name) = (stream.as_str().unwrap(), name.as_str().unwrap());
        lines.push((
            format!("event {stream} {name} fixture {note}"),
            event.to_string(),
        ));
    };
    for fixture in [
        "wifi-band.stream",
        "wifi-connect.stream",
        "wifi-scan.stream",
        "wifi-secret.stream",
        "continuous.streams",
        "network-health.stream",
        "network-statistics.stream",
        "vpn.stream",
        "hotspot.stream",
    ] {
        for each in bodies[fixture]["events"].as_array().unwrap() {
            event(fixture, each);
        }
    }
    for stream in ["network_stream", "status_stream"] {
        for (name, each) in shell[stream].as_object().unwrap() {
            event(name, each);
        }
    }
    for name in ["connect_success", "connect_error"] {
        lines.push((format!("record {name}"), shell[name].to_string()));
    }
    Ok(())
}

/// Starts an operation over D-Bus and gives it up. A socket forgets an operation with
/// the reply to its cancellation, so only a caller on the bus hears the end of it.
fn give_up(
    rig: &Rig,
    sent: &mut Sent,
    (method, params): (&str, Value),
    ready: impl FnMut() -> bool,
) -> Result<()> {
    let bus = rig.dbus()?;
    let signals = bus.receive_signal("Event")?;
    let started: Value = serde_json::from_str(&call(rig, method, &params.to_string())?)?;
    let started = &started["data"]["result"];
    let id = started["request_id"].as_str().context("nothing started")?;
    until(ready)?;
    let reply: String = bus.call("Cancel", &(id,))?;
    sent.push((format!("reply cancel {method}"), steady(&reply)));
    for signal in signals {
        let (stream, text): (String, String) = signal.body().deserialize()?;
        let event: Value = serde_json::from_str(&text)?;
        let ended = ["cancelled", "complete", "failed", "succeeded"];
        if stream == started["stream"] && ended.iter().any(|end| event["event"] == *end) {
            anyhow::ensure!(event["event"] == "cancelled", "{method}: {event}");
            sent.push((format!("event {stream} cancelled {method}"), steady(&text)));
            break;
        }
    }
    let waiting = rig
        .runtime
        .wait_for_tasks(&[id.to_owned()], Duration::from_secs(5));
    anyhow::ensure!(waiting.is_empty(), "{waiting:?} did not end");
    Ok(())
}

fn call(rig: &Rig, method: &str, text: &str) -> Result<String> {
    Ok(rig.dbus()?.call("Call", &(method, text))?)
}

fn target() -> Value {
    json!({"ssid":"Example", "ap_path":AP, "security":"open"})
}

/// Reads of an idle and then a connected device, and what its subscribers hear.
fn reads(sent: &mut Sent) -> Result<()> {
    let rig = Rig::new([Outcome::Connected; 2])?;
    let mut daemon = Recorder::new(&rig)?;
    let empty = [
        "wifi.status",
        "network.connectivity",
        "network.inventory",
        "network.devices",
        "network.connections",
        "network.status",
        "hotspot.capabilities",
        "hotspot.status",
        "hotspot.stop",
        "vpn.list",
        "vpn.status",
        "vpn.disconnect",
        "wifi.saved",
        "wifi.networks",
        "wifi.disconnect",
        "wifi.secret.capabilities",
    ];
    for method in empty {
        daemon.call(&format!("{method} idle"), json!({}))?;
    }
    // As a caller may write them: with spaces, in another order, and with less in them.
    for (name, line) in [
        (
            "wifi.setEnabled spaced",
            r#"{"op":"call", "id":"call", "method":"wifi.setEnabled", "params": {"enabled":  true,  "also": 1}}"#,
        ),
        (
            "wifi.scan reordered",
            r#"{"op":"call", "id":"call", "method":"wifi.scan", "params":{"strict":true, "cache":1}}"#,
        ),
        (
            "wifi.status without parameters",
            r#"{"op":"call", "id":"call", "method":"wifi.status"}"#,
        ),
        (
            "wifi.setEnabled without parameters",
            r#"{"op":"call", "id":"call", "method":"wifi.setEnabled"}"#,
        ),
        (
            "wifi.status null",
            r#"{"op":"call", "id":"call", "method":"wifi.status", "params":null}"#,
        ),
        (
            "no.such unknown",
            r#"{"op":"call", "id":"call", "method":"no.such"}"#,
        ),
    ] {
        let reply = daemon.send_line(line)?;
        let ok = serde_json::from_str::<Value>(reply.get())?["ok"] == true;
        let kind = if ok { "reply" } else { "refusal" };
        daemon.keep(&format!("{kind} {name} by socket"), reply.get());
    }
    for (name, streams) in [
        ("subscribe default", json!([])),
        ("subscribe twice", json!(["vpn", "hotspot", "vpn"])),
        (
            "subscribe unknown",
            json!(["wifi.status", "no.such", "daemon.request"]),
        ),
    ] {
        let reply = daemon.operation(
            &format!("reply {name}"),
            json!({"op":"subscribe", "id":"subscribe", "streams":streams}),
        )?;
        if reply["ok"] != true {
            continue;
        }
        for stream in reply["data"]["subscription"]["streams"].as_array().unwrap() {
            let stream = stream.as_str().unwrap();
            daemon.event(&format!("{stream} subscribed"))?;
            if ["wifi.status", "network.connectivity"].contains(&stream) {
                daemon.event(&format!("{stream} changed idle"))?;
            }
        }
        let id = reply["data"]["subscription"]["id"].clone();
        daemon.operation(
            &format!("reply cancel {name}"),
            json!({"op":"cancel", "id":"cancel", "request_id":id}),
        )?;
        daemon.event("daemon.subscription cancelled")?;
        daemon.operation(
            &format!("refusal cancel {name}"),
            json!({"op":"cancel", "id":"cancel", "request_id":id}),
        )?;
        daemon.event("daemon.request cancelled unknown")?;
    }

    let subscription = daemon.send(
        &json!({"op":"subscribe", "id":"subscribe", "streams":["network.inventory", "wifi.networks", "wifi.secret"]}),
    )?;
    let subscription: Value = serde_json::from_str(subscription.get())?;
    assert_eq!(subscription["ok"], true);
    for stream in ["network.inventory", "wifi.networks"] {
        daemon.events(stream, "idle", &["changed"])?;
    }
    let started = daemon.call(
        "wifi.connectTarget",
        json!({"target":target(), "password":null}),
    )?;
    let id = started["data"]["result"]["request_id"].clone();
    daemon.event("wifi.connect started")?;
    for step in 1..=5 {
        daemon.event(&format!("wifi.connect progress {step}"))?;
    }
    daemon.event("wifi.connect succeeded")?;
    daemon.call("operation.status finished", json!({"request_id":id}))?;
    for method in empty.iter().filter(|name| **name != "wifi.disconnect") {
        if !["hotspot.stop", "vpn.disconnect"].contains(method) {
            daemon.call(&format!("{method} connected"), json!({}))?;
        }
    }
    daemon.events("network.inventory", "connected", &["changed"])?;
    daemon.call("wifi.networks cached", json!({"cached":true}))?;
    daemon.call("wifi.band.status", json!({"path":PROFILE}))?;
    profile(&mut daemon)?;
    let params = json!({"path":PROFILE, "band":"2.4"});
    daemon.call("wifi.band.set inactive", params)?;
    daemon.events("wifi.band", "inactive", &["started", "progress", "failed"])?;
    daemon.settle(&rig);
    let payload = json!({"payload":"WIFI:T:nopass;S:Example;;", "remember":false});
    daemon.call("wifi.qr.connect", payload)?;
    daemon.event("wifi.connect succeeded qr")?;
    daemon.settle(&rig);
    for note in ["", "again"] {
        daemon.call(
            format!("wifi.profile.operation forget {note}").trim_end(),
            json!({"operation":"forget", "request_id":"forget-1", "target":target()}),
        )?;
    }
    daemon.call("wifi.disconnect connected", json!({}))?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// Everything that can be asked about the one saved profile.
fn profile(daemon: &mut Recorder) -> Result<()> {
    for operation in ["details", "share", "reveal-secret"] {
        daemon.call(
            &format!("wifi.profile.operation {operation}"),
            json!({"operation":operation, "path":PROFILE}),
        )?;
    }
    for operation in [
        "set-remember",
        "set-autoconnect",
        "set-casting",
        "set-send-hostname",
    ] {
        daemon.call(
            &format!("wifi.profile.operation {operation}"),
            json!({"operation":operation, "path":PROFILE, "enabled":true}),
        )?;
    }
    daemon.call(
        "wifi.profile.operation set-mac-randomization",
        json!({"operation":"set-mac-randomization", "path":PROFILE, "randomized":true}),
    )?;
    let settings = |version: &str| {
        json!({"operation":"update", "path":PROFILE, "settings":{
            "autoconnect":true, "metered":"unknown", "mac_address_policy":"default",
            "ipv4":{"method":"auto"}, "ipv6":{"method":"auto"}, "expected_version":version,
        }})
    };
    daemon.call("wifi.profile.operation update stale", settings("stale"))?;
    let params = json!({"operation":"details", "path":PROFILE});
    let details = daemon.quietly("wifi.profile.operation", params)?;
    let version = details["data"]["result"]["version"].as_str().unwrap();
    daemon.call("wifi.profile.operation update", settings(version))?;
    daemon.call("network.activateProfile unknown", json!({"uuid":"missing"}))?;
    daemon.call("network.deactivate unknown", json!({"path":"/missing"}))?;
    daemon.call("network.deactivate", json!({"path":ACTIVE}))?;
    Ok(())
}

/// A connection that leads to a sign-in page, and who may open it.
fn portal(sent: &mut Sent) -> Result<()> {
    let rig = Rig::on_one_bus([Outcome::Connected])?;
    let mut daemon = Recorder::new(&rig)?;
    daemon.call("network.portalPrepare idle", json!({"mode":"manual"}))?;
    rig.fake.state.lock().unwrap().captive = true;
    let started = daemon.quietly("wifi.connectTarget", json!({"target":target()}))?;
    let id = started["data"]["result"]["request_id"].clone();
    daemon.event("wifi.connect succeeded captive")?;
    daemon.settle(&rig);
    daemon.call("network.connectivity captive", json!({}))?;
    daemon.call(
        "network.portalPrepare no request",
        json!({"mode":"automatic"}),
    )?;
    daemon.call(
        "network.portalPrepare another request",
        json!({"mode":"automatic", "connect_request_id":"connect-0"}),
    )?;
    let automatic = json!({"mode":"automatic", "connect_request_id":id});
    let prepared = daemon.call("network.portalPrepare automatic", automatic.clone())?;
    daemon.call("network.portalPrepare automatic again", automatic)?;
    let launch = json!({"launch_id":prepared["data"]["portal"]["intent"]["launch_id"]});
    let opened = json!({"launch_id":launch["launch_id"], "outcome":"opened"});
    daemon.call("network.portalComplete too early", opened.clone())?;
    daemon.call("network.portalClaim", launch.clone())?;
    daemon.call("network.portalClaim again", launch)?;
    daemon.call("network.portalComplete", opened)?;
    daemon.call(
        "network.portalPrepare manual",
        json!({"mode":"manual", "fallback":true}),
    )?;
    daemon.call(
        "network.portalPrepare manual with a request",
        json!({"mode":"manual", "connect_request_id":"connect-1"}),
    )?;
    daemon.call(
        "network.portalClaim missing",
        json!({"launch_id":"missing"}),
    )?;
    daemon.call(
        "network.portalComplete missing",
        json!({"launch_id":"missing", "outcome":"failed"}),
    )?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// Connections that fail, wait and are given up.
fn connections(sent: &mut Sent) -> Result<()> {
    let rig = Rig::new([
        Outcome::DhcpFailed,
        Outcome::AwaitingSecrets,
        Outcome::AwaitingSecrets,
        Outcome::NoSecrets,
    ])?;
    let waits = || rig.fake.state.lock().unwrap().current == Some(Outcome::AwaitingSecrets);
    let mut daemon = Recorder::new(&rig)?;
    let fail = |daemon: &mut Recorder, note: &str, params: Value| -> Result<()> {
        daemon.call(&format!("wifi.connectTarget {note}"), params)?;
        daemon.event(&format!("wifi.connect failed {note}"))?;
        daemon.settle(&rig);
        Ok(())
    };
    fail(&mut daemon, "dhcp-failed", json!({"target":target()}))?;
    let elsewhere = json!({"key":"ssid-hex:4e6f74206865726521|security:personal"});
    fail(&mut daemon, "not-found", elsewhere)?;

    let started = daemon.quietly("wifi.connectTarget", json!({"target":target()}))?;
    let id = started["data"]["result"]["request_id"].clone();
    let verifying = r#""phase":"verifying""#;
    while !daemon
        .hear("wifi.connect progress")?
        .get()
        .contains(verifying)
    {}
    daemon.call("operation.status running", json!({"request_id":id}))?;
    daemon.call(
        "operation.status unknown",
        json!({"request_id":"connect-0"}),
    )?;
    daemon.call("operation.status blank", json!({"request_id":" "}))?;
    daemon.call("wifi.connectTarget twice", json!({"target":target()}))?;
    daemon.operation(
        "reply cancel operation",
        json!({"op":"cancel", "id":"cancel", "request_id":id}),
    )?;
    daemon.event("daemon.request cancelled")?;
    daemon.started = id.as_str().map(str::to_owned);
    daemon.settle(&rig);

    let connect = ("wifi.connectTarget", json!({"target":target()}));
    give_up(&rig, &mut daemon.sent, connect, waits)?;

    fail(&mut daemon, "no-secrets", json!({"target":target()}))?;
    daemon.call(
        "wifi.connectTarget still no secrets",
        json!({"target":target()}),
    )?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// The other operations with a stream of their own.
fn operations(sent: &mut Sent) -> Result<()> {
    let rig = Rig::new([
        Outcome::Connected,
        Outcome::Connected,
        Outcome::DhcpFailed,
        Outcome::Connected,
        Outcome::AwaitingSecrets,
    ])?;
    let mut daemon = Recorder::new(&rig)?;

    daemon.call("wifi.scan impossible", json!({"timeout":3}))?;
    daemon.events(
        "wifi.scan",
        "impossible",
        &["status", "warning", "snapshot", "complete"],
    )?;
    daemon.settle(&rig);
    daemon.call("wifi.scan strict", json!({"timeout":3, "strict":true}))?;
    daemon.events("wifi.scan", "strict", &["failed"])?;
    daemon.settle(&rig);
    rig.fake.state.lock().unwrap().scans = Some(false);
    let scan = ("wifi.scan", json!({"timeout":30}));
    give_up(&rig, &mut daemon.sent, scan, || true)?;

    daemon.call("network.statistics.watch", json!({"interval_ms":200}))?;
    daemon.events("network.statistics", "", &["started", "sample"])?;
    let id = daemon.event("network.statistics sample second")?["request_id"].clone();
    daemon.operation(
        "reply cancel statistics",
        json!({"op":"cancel", "id":"cancel", "request_id":id}),
    )?;
    daemon.settle(&rig);
    let watch = ("network.statistics.watch", json!({}));
    give_up(&rig, &mut daemon.sent, watch, || true)?;

    daemon.call(
        "hotspot.start",
        json!({"ssid":"sample-hotspot", "passphrase":"ex4mple7pa5s", "device":DEVICE}),
    )?;
    daemon.events("hotspot", "", &["started", "progress", "succeeded"])?;
    daemon.settle(&rig);
    daemon.call("hotspot.status running", json!({}))?;
    daemon.call("hotspot.stop", json!({}))?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// A saved VPN that connects, one that fails, and one that is given up.
fn vpn(sent: &mut Sent) -> Result<()> {
    let rig = Rig::with(
        [
            Outcome::Connected,
            Outcome::DhcpFailed,
            Outcome::AwaitingSecrets,
        ],
        true,
    )?;
    let mut daemon = Recorder::new(&rig)?;
    daemon.call("vpn.list saved", json!({}))?;
    for (note, last) in [("connected", "succeeded"), ("failed", "failed")] {
        daemon.call(
            &format!("vpn.connect {note}"),
            json!({"uuid":"test-vpn", "timeout":5}),
        )?;
        daemon.events("vpn", note, &["started", "progress", last])?;
        daemon.settle(&rig);
        daemon.call(&format!("vpn.status {note}"), json!({}))?;
        daemon.call(
            &format!("vpn.disconnect {note}"),
            json!({"uuid":"test-vpn"}),
        )?;
    }
    let connect = ("vpn.connect", json!({"uuid":"test-vpn"}));
    let state = &rig.fake.state;
    give_up(&rig, &mut daemon.sent, connect, || {
        state.lock().unwrap().activations.len() == 3
    })?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// Prompts for a secret, their answers and what follows them.
fn secrets(sent: &mut Sent) -> Result<()> {
    use crate::daemon_secret::recorded::{ask, follow};
    let rig = Rig::new([])?;
    let mut daemon = Recorder::new(&rig)?;
    let subscribed = daemon.send(
        &json!({"op":"subscribe", "id":"subscribe", "streams":["wifi.secret", "network.health"]}),
    )?;
    let subscribed: Value = serde_json::from_str(subscribed.get())?;
    assert_eq!(subscribed["ok"], true);
    assert_eq!(rig.secret_owners().len(), 1);
    let owners = || rig.secret_owners();
    let security = "802-11-wireless-security";

    let prompt = ask(&rig.runtime, owners(), security, &["psk"], true, false);
    daemon.event("wifi.secret requested password")?;
    daemon.call(
        "wifi.secret.provide temporary",
        json!({"request_id":prompt.id, "values":{"psk":"synthetic"}, "save":false}),
    )?;
    daemon.call(
        "wifi.secret.provide saved",
        json!({"request_id":prompt.id, "password":"synthetic"}),
    )?;
    daemon.call(
        "wifi.secret.provide second",
        json!({"request_id":prompt.id, "password":"synthetic"}),
    )?;
    let prompt = ask(
        &rig.runtime,
        owners(),
        "802-1x",
        &["password", "pin"],
        false,
        true,
    );
    daemon.event("wifi.secret requested enterprise")?;
    daemon.call(
        "wifi.secret.provide migration",
        json!({"request_id":prompt.id, "password":"synthetic", "save":true}),
    )?;
    daemon.call(
        "wifi.secret.provide not saved",
        json!({"request_id":prompt.id, "password":"synthetic", "save":false}),
    )?;
    let prompt = ask(
        &rig.runtime,
        owners(),
        "vpn",
        &["gateway-code"],
        false,
        false,
    );
    daemon.event("wifi.secret requested vpn")?;
    daemon.call(
        "wifi.secret.provide cancel",
        json!({"request_id":prompt.id, "cancel":true}),
    )?;
    follow(&rig.runtime);
    for note in ["activation-finished", "expired", "displaced"] {
        daemon.event(&format!("wifi.secret cancelled {note}"))?;
    }
    daemon.event("wifi.secret delivered")?;
    daemon.event("wifi.secret persistence stored")?;
    daemon.event("wifi.secret persistence failed")?;

    // A signal reaches the daemon the way NetworkManager sends it.
    let server = &rig.fake._peer.server;
    emit(
        server,
        DEVICE,
        "org.freedesktop.NetworkManager.Device",
        "StateChanged",
        &(120_u32, 60_u32, 7_u32),
    )?;
    daemon.event("network.health device")?;
    emit(
        server,
        ACTIVE,
        "org.freedesktop.NetworkManager.Connection.Active",
        "StateChanged",
        &(4_u32, 2_u32),
    )?;
    daemon.event("network.health connection")?;
    emit(
        server,
        ACTIVE,
        "org.freedesktop.NetworkManager.VPN.Connection",
        "VpnStateChanged",
        &(6_u32, 9_u32),
    )?;
    daemon.event("network.health vpn")?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

fn emit<B: serde::Serialize + zbus::zvariant::DynamicType>(
    server: &crate::sync_dbus::Connection,
    path: &str,
    interface: &str,
    name: &str,
    body: &B,
) -> Result<()> {
    let sent = server
        .inner()
        .emit_signal(None::<&str>, path, interface, name, body);
    Ok(tokio::runtime::Handle::current().block_on(sent)?)
}

/// A log of three records, and a daemon that logs into a file.
fn logs(sent: &mut Sent) -> Result<()> {
    use crate::log_store::{LogStore, Record, tests::Directory};
    let directory = Directory::new();
    let record = |timestamp_ms, level, message: &str, fields: Value| Record {
        timestamp_ms,
        run_ms: 1_762_000_000_000,
        level,
        target: "nm_daemon::connect".into(),
        message: message.into(),
        fields: fields.to_string(),
    };
    let written = [
        record(
            1_762_000_000_100,
            3,
            "Wi-Fi connection started",
            json!({"ssid":"Example"}),
        ),
        record(1_762_000_000_200, 5, "poll", json!({})),
        record(
            1_762_000_000_300,
            1,
            "x",
            json!({"text":"y".repeat(65_536)}),
        ),
    ];
    let runtime = tokio::runtime::Handle::current();
    runtime.block_on(async {
        let mut store = LogStore::open(&directory.database()).await?;
        store.append(&written, 1_762_000_000_300).await
    })?;
    let fallback = directory.0.join("fallback.log");
    let (_, guard) = crate::logging::store_layer(directory.database(), fallback)?;

    let mut fake = FakeNm::new([], false)?;
    fake.nm.configure(|config| config.logs = Some(guard.logs()));
    let rig = Rig::on(TestBus::new()?, fake)?;
    let mut daemon = Recorder::new(&rig)?;
    for (note, params) in [
        ("newest", json!({})),
        ("everything", json!({"level":"trace", "limit":500})),
        ("page", json!({"limit":1})),
        ("before", json!({"before":3, "limit":1})),
        ("after", json!({"after":1, "level":"trace", "limit":1})),
        (
            "since",
            json!({"since_ms":1_762_000_000_300_i64, "level":"error"}),
        ),
        ("contains", json!({"contains":"EXAMPLE"})),
        ("nothing", json!({"contains":"no such text"})),
        ("limit of 0", json!({"limit":0})),
        ("limit of 501", json!({"limit":501})),
        ("after and before", json!({"after":1, "before":3})),
        ("unknown level", json!({"level":"fatal"})),
    ] {
        daemon.call(&format!("daemon.logs {note}"), params)?;
    }
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()?;

    let mut fake = FakeNm::new([], false)?;
    fake.nm
        .configure(|config| config.log_file = Some("/tmp/nm-daemon.log".into()));
    let rig = Rig::on(TestBus::new()?, fake)?;
    let mut daemon = Recorder::new(&rig)?;
    daemon.call("daemon.logs in a file", json!({}))?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

/// NetworkManager is gone.
fn absence(sent: &mut Sent) -> Result<()> {
    let rig = Rig::new([])?;
    let mut daemon = Recorder::new(&rig)?;
    rig.fake._peer.server.clone().close()?;
    daemon.call("wifi.status unavailable", json!({}))?;
    sent.append(&mut daemon.sent);
    drop(daemon);
    rig.finish()
}

fn check(part: &str, record: fn(&mut Sent) -> Result<()>) -> Result<()> {
    isolated(&format!("{}::{part}", module_path!()), || {
        let mut sent = Vec::new();
        record(&mut sent)?;
        let lines = sent.iter().map(|(name, text)| format!("{name}\t{text}"));
        if let Some(directory) = std::env::var_os("NM_WIRE_RECORD") {
            let text: String = lines.map(|line| line + "\n").collect();
            let file = std::path::Path::new(&directory).join(part);
            return Ok(std::fs::write(file, format!("# {part}\n{text}"))?);
        }
        let mut frozen = FROZEN
            .lines()
            .skip_while(|line| *line != format!("# {part}"))
            .skip(1)
            .take_while(|line| !line.starts_with("# "));
        for line in lines {
            assert_eq!(Some(line.as_str()), frozen.next());
        }
        assert_eq!(frozen.next(), None, "a message is no longer sent");
        Ok(())
    })
}

macro_rules! parts {
    ($($part:ident: $record:path,)*) => {
        $(#[test]
        fn $part() -> Result<()> {
            check(stringify!($part), $record)
        })*
        const PARTS: &[&str] = &[$(stringify!($part)),*];
    };
}
parts! {
    registry_text: registry,
    fixture_text: fixtures,
    read_text: reads,
    portal_text: portal,
    connection_text: connections,
    operation_text: operations,
    vpn_text: vpn,
    secret_text: secrets,
    absence_text: absence,
    logs_text: logs,
    refusal_text: refusals::record,
}

#[test]
fn every_method_and_stream_has_a_frozen_text() {
    let parts: Vec<_> = FROZEN
        .lines()
        .filter_map(|it| it.strip_prefix("# "))
        .collect();
    assert_eq!(parts, PARTS);
    let starts = |start: String| {
        let found = FROZEN.lines().any(|line| line.starts_with(&start));
        assert!(found, "{start}");
    };
    for method in Method::ALL {
        starts(format!("registry method {}\t", method.name()));
        starts(format!("reply {} ", method.name()));
        starts(format!("refusal {} ", method.name()));
    }
    for stream in STREAMS {
        starts(format!("registry stream {}\t", stream.stream));
        starts(format!("event {} ", stream.stream));
    }
}
