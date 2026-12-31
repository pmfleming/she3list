//! The exact text of the daemon's messages, as they come off its own socket.
//!
//! The contract tests compare JSON values, which does not show the order of the keys.
//! This one runs the daemon's program on a private bus with a made-up BlueZ and obexd,
//! and compares every message with `bt_api::fixtures::FROZEN_TEXT`: a name, a tab and the
//! text. Only what differs from run to run is replaced, see [`Transcript::steady`].
//!
//! `BT_WIRE_RECORD=<file>` writes what was sent instead of comparing it.
//!
//! Never switched here: the power of all adapters at once, and no operation powers an
//! adapter on. The daemon of before the types, which the texts come from, would write to
//! the `/dev/rfkill` of the machine that runs the test. `src/daemon/tests/forced.rs` has
//! these, and what no caller can bring about.
use std::{
    collections::VecDeque,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};
use zbus::Connection;

mod bluez;
mod bus;
mod obexd;
#[path = "../in_process/profiles.rs"]
mod profiles;
#[path = "../../src/test_bus.rs"]
mod test_bus;

use bluez::{Connects, Error, Radio};
use test_bus::{Bus, Process};

const FROZEN: &str = bt_api::fixtures::FROZEN_TEXT;

/// The messages in the order in which they were asked for.
#[derive(Default)]
struct Transcript {
    messages: Vec<(String, String)>,
    identities: Vec<String>,
}

impl Transcript {
    fn record(&mut self, name: String, text: &str) {
        let text = self.steady(text);
        self.messages.push((name, text));
    }

    /// Replaces random identities by a number, and what the clock and the radio of the
    /// machine say by one value.
    fn steady(&mut self, text: &str) -> String {
        let mut text = self.numbered(text);
        for (key, value) in [
            (r#""observed_at_ms":"#, "1700000000000"),
            (r#""last_seen_ms":"#, "1700000000000"),
            (r#""hard_blocked":"#, "false"),
            (r#""operational":"#, "true"),
            (r#""rfkill_present":"#, "true"),
            (r#""soft_blocked":"#, "false"),
        ] {
            text = replaced(&text, key, |old| {
                if old == "null" { old } else { value }.into()
            });
        }
        // How many states were passed over depends on timing.
        let epoch = r#""epoch":"00000000-0000-4000-8000-"#;
        text = replaced_after(&text, epoch, r#""revision":"#, "7");
        // Its own words for a name without a service differ between versions of the bus.
        replaced_after(&text, "activate and ping obexd", ": ", "made up\"")
    }

    /// Random identities are UUIDs of version four. Those of Bluetooth services are not.
    fn numbered(&mut self, text: &str) -> String {
        let mut steady = String::new();
        let mut rest = text;
        while let Some(character) = rest.chars().next() {
            let known = [36, 32].iter().find_map(|length| {
                let id = rest.get(..*length)?;
                random_identity(id).then_some(id)
            });
            let Some(id) = known else {
                steady.push(character);
                rest = &rest[character.len_utf8()..];
                continue;
            };
            let number = self.identities.iter().position(|it| it == id);
            let number = number.unwrap_or_else(|| {
                self.identities.push(id.into());
                self.identities.len() - 1
            });
            let id_like = format!("00000000-0000-4000-8000-{number:012}");
            steady += &match id.len() {
                36 => id_like,
                _ => id_like.replace('-', ""),
            };
            rest = &rest[id.len()..];
        }
        steady
    }

    /// `record` is the variable with the file to write instead.
    fn check(&self, frozen: &str, record: &str) {
        let sent: String = self
            .messages
            .iter()
            .map(|(name, text)| format!("{name}\t{text}\n"))
            .collect();
        if let Some(file) = std::env::var_os(record) {
            std::fs::write(file, sent).unwrap();
            return;
        }
        for (sent, frozen) in sent.lines().zip(frozen.lines()) {
            assert_eq!(sent, frozen);
        }
        assert_eq!(sent.lines().count(), frozen.lines().count());
    }
}

/// With its dashes, or without.
fn random_identity(text: &str) -> bool {
    let dashes: &[usize] = if text.len() == 36 {
        &[8, 13, 18, 23]
    } else {
        &[]
    };
    let version = if text.len() == 36 { 14 } else { 12 };
    text.bytes().enumerate().all(|(at, byte)| match byte {
        b'-' => dashes.contains(&at),
        b'0'..=b'9' | b'a'..=b'f' => !dashes.contains(&at) && (at != version || byte == b'4'),
        _ => false,
    })
}

/// Replaces every value after `key`, up to the comma or brace that ends it.
fn replaced(text: &str, key: &str, value: impl Fn(&str) -> String) -> String {
    let mut parts = text.split(key);
    let mut replaced = parts.next().unwrap().to_owned();
    for part in parts {
        let end = part.find([',', '}']).unwrap();
        replaced += key;
        replaced += &value(&part[..end]);
        replaced += &part[end..];
    }
    replaced
}

/// Replaces the value of the first `key` after each `mark`.
fn replaced_after(text: &str, mark: &str, key: &str, value: &str) -> String {
    let mut parts = text.split(mark);
    let mut replaced = parts.next().unwrap().to_owned();
    for part in parts {
        let start = part.find(key).unwrap() + key.len();
        let end = start + part[start..].find([',', '}']).unwrap();
        replaced += mark;
        replaced += &part[..start];
        replaced += value;
        replaced += &part[end..];
    }
    replaced
}

/// A connection to the daemon's socket.
struct Caller {
    stream: BufReader<UnixStream>,
    /// Events that came while another line was awaited: their stream and text.
    events: VecDeque<(String, String)>,
    /// What was cancelled by its id. The framework drops the events that come after the
    /// answer to that, so whether the last one arrives is a matter of luck.
    cancelled: Vec<String>,
}

impl Caller {
    async fn new(runtime: &Path) -> Self {
        let path = runtime.join("bt-daemon.sock");
        let stream = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match UnixStream::connect(&path).await {
                    Ok(stream) => return stream,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("the daemon's socket");
        Self {
            stream: BufReader::new(stream),
            events: VecDeque::new(),
            cancelled: Vec::new(),
        }
    }

    async fn line(&mut self) -> String {
        let mut line = String::new();
        let read = self.stream.read_line(&mut line);
        let read = tokio::time::timeout(Duration::from_secs(20), read).await;
        assert!(read.expect("a line in time").unwrap() > 0, "socket closed");
        line.pop();
        line
    }

    /// The line around a message is the framework's, and is checked here: that of a call
    /// has its keys in another order than the others.
    async fn request(&mut self, line: Value) -> String {
        let id = line["id"].as_str().unwrap().to_owned();
        let text = format!("{line}\n");
        self.stream
            .get_mut()
            .write_all(text.as_bytes())
            .await
            .unwrap();
        let before = if id == "call" {
            format!(r#"{{"kind":"response","id":"{id}","ok":true,"response":"#)
        } else {
            format!(r#"{{"id":"{id}","kind":"response","ok":true,"response":"#)
        };
        loop {
            let line = self.line().await;
            if let Some(answer) = line.strip_prefix(&before) {
                return answer.strip_suffix('}').unwrap().into();
            }
            self.keep(&line);
        }
    }

    fn keep(&mut self, line: &str) {
        let event: Value = serde_json::from_str(line).unwrap();
        let stream = event["stream"].as_str().unwrap_or_else(|| panic!("{line}"));
        let text = line
            .strip_prefix(r#"{"event":"#)
            .and_then(|line| {
                line.strip_suffix(&format!(r#","kind":"event","stream":"{stream}"}}"#))
            })
            .unwrap_or_else(|| panic!("{line}"));
        let id = event["event"]["data"]["request_id"].as_str();
        if !id.is_some_and(|id| self.cancelled.iter().any(|it| it == id)) {
            self.events.push_back((stream.into(), text.into()));
        }
    }

    async fn cancel(&mut self, id: &Value) -> String {
        self.cancelled.push(id.as_str().unwrap().into());
        self.request(json!({"op": "cancel", "id": "cancel", "request_id": id}))
            .await
    }

    async fn call(&mut self, method: &str, params: Value) -> String {
        self.request(json!({"op": "call", "id": "call", "method": method, "params": params}))
            .await
    }

    /// The next event of a stream, and that it is of this kind.
    async fn event(&mut self, stream: &str, kind: &str) -> String {
        loop {
            if let Some(at) = self.events.iter().position(|(it, _)| it == stream) {
                let (_, text) = self.events.remove(at).unwrap();
                let event: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(event["event"], kind, "{text}");
                return text;
            }
            let line = self.line().await;
            self.keep(&line);
        }
    }

    /// Asks again until the answer is the expected one, for what the daemon learns by itself.
    async fn until(&mut self, method: &str, expected: impl Fn(&Value) -> bool) {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let answer = self.call(method, json!({})).await;
                if expected(&serde_json::from_str(&answer).unwrap()) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{method} never gave the expected answer"));
    }
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// All that a chapter of the test needs.
struct Story {
    transcript: Transcript,
    caller: Caller,
    radio: Radio,
    bluez: Connection,
    obexd: Connection,
    files: tempfile::TempDir,
    lantern: String,
    keyboard: String,
    bell: String,
}

const CHANGED: &str = "bluetooth.changed";
const OPERATION: &str = "bluetooth.operation";
const PAIRING: &str = "pairing.request";
const SCAN: &str = "bluetooth.scan";
const OBEX: &str = "bluetooth.obex.transfer";
const AUDIO: &str = "bluetooth.audio.changed";
const NOBODY: &str = "device-nobody";

impl Story {
    /// Records an answer that is a reply.
    async fn reply(&mut self, method: &str, note: &str, params: Value) -> Value {
        self.answer("reply", method, note, params).await
    }
    /// Records an answer that is a refusal.
    async fn refusal(&mut self, method: &str, note: &str, params: Value) {
        self.answer("error", method, note, params).await;
    }
    async fn answer(&mut self, kind: &str, method: &str, note: &str, params: Value) -> Value {
        let text = self.caller.call(method, params).await;
        self.keep(kind, method, note, &text)
    }
    fn keep(&mut self, kind: &str, method: &str, note: &str, text: &str) -> Value {
        let value = parse(text);
        assert_eq!(value["ok"], kind == "reply", "{method} {note}: {text}");
        let name = format!("{kind} {method} {note}");
        self.transcript.record(name.trim_end().into(), text);
        value
    }
    async fn event(&mut self, stream: &str, kind: &str, note: &str) -> Value {
        let text = self.caller.event(stream, kind).await;
        let name = format!("event {stream} {kind} {note}");
        self.transcript.record(name.trim_end().into(), &text);
        parse(&text)
    }
    /// Starts an operation, and records its answer, its stages and its end.
    async fn operation(
        &mut self,
        note: &str,
        device: &str,
        mut params: Value,
        stages: &[&str],
        end: &str,
    ) {
        let operation = note.split(' ').next().unwrap();
        params["key"] = device.into();
        params["operation"] = operation.into();
        self.reply("bluetooth.device.operation", note, params).await;
        self.caller.event(OPERATION, "started").await;
        for stage in stages {
            let event = self
                .event(OPERATION, "progress", &format!("{note}: {stage}"))
                .await;
            assert_eq!(event["data"]["stage"], *stage);
        }
        self.event(OPERATION, end, note).await;
    }
    async fn operation_fails(&mut self, note: &str, params: Value, stages: &[&str]) {
        let device = self.lantern.clone();
        self.operation(note, &device, params, stages, "failed")
            .await;
    }
    async fn operation_completes(&mut self, note: &str, params: Value, stages: &[&str]) {
        let device = self.lantern.clone();
        self.operation(note, &device, params, stages, "completed")
            .await;
    }
    async fn study(&mut self) -> String {
        let snapshot = parse(&self.caller.call("bluetooth.snapshot", json!({})).await);
        adapter(&snapshot, "02:00:00:00:00:A0")
    }
    async fn attic(&mut self) -> String {
        let snapshot = parse(&self.caller.call("bluetooth.snapshot", json!({})).await);
        adapter(&snapshot, "02:00:00:00:00:A1")
    }
    fn connects(&self, how: Connects) {
        *self.radio.connects.lock().unwrap() = how;
    }

    async fn reading(&mut self) {
        self.reply("bluetooth.protocol.describe", "", json!({}))
            .await;
        self.reply("bluetooth.snapshot", "", json!({})).await;
        self.reply("bluetooth.snapshot", "ignores what it is given", json!([1]))
            .await;
        self.refusal("bluetooth.audio.snapshot", "", json!({}))
            .await;
        self.reply("bluetooth.obex.snapshot", "without obexd", json!({}))
            .await;
        self.obexd.request_name("org.bluez.obex").await.unwrap();
        self.caller
            .until("bluetooth.obex.snapshot", |it| {
                it["data"]["obex"]["incoming_authorization"] == true
            })
            .await;
        self.reply("bluetooth.obex.snapshot", "", json!({})).await;
        self.reply("bluetooth.requests.snapshot", "empty", json!({}))
            .await;
        let streams = [CHANGED, PAIRING, OPERATION, SCAN, OBEX, AUDIO];
        let subscribe = json!({"op": "subscribe", "id": "sub", "streams": streams});
        let text = self.caller.request(subscribe).await;
        self.keep("reply", "subscribe", "", &text);
        self.event(CHANGED, "subscribed", "").await;
        self.event(AUDIO, "unavailable", "").await;
    }

    async fn refused_by_the_line(&mut self) {
        for (note, streams) in [
            ("unknown", json!(["bluetooth.changed", "bluetooth.weather"])),
            ("none", json!([])),
        ] {
            let subscribe = json!({"op": "subscribe", "id": "sub", "streams": streams});
            let text = self.caller.request(subscribe).await;
            self.keep("error", "subscribe", note, &text);
        }
        let subscribe = json!({"op": "subscribe", "id": "sub", "streams": [SCAN]});
        let answer = parse(&self.caller.request(subscribe).await);
        for note in ["subscription", "subscription again"] {
            let id = &answer["data"]["subscription"]["id"];
            let text = self.caller.cancel(id).await;
            let kind = if note.ends_with("again") {
                "error"
            } else {
                "reply"
            };
            self.keep(kind, "cancel", note, &text);
        }
        self.refusal("bluetooth.weather", "", json!({})).await;
        self.refusal("", "without a name", json!({})).await;
        self.refusal(&"long".repeat(100), "", json!({})).await;
    }

    async fn adapters(&mut self) {
        let (study, attic) = (self.study().await, self.attic().await);
        let method = "bluetooth.setPowered";
        for (note, params) in [
            ("nothing", json!({})),
            ("a list", json!([true])),
            ("null", json!(null)),
            ("powered as text", json!({"powered": "yes"})),
            (
                "adapter as a number",
                json!({"adapter_key": 1, "powered": true}),
            ),
            (
                "adapter as empty text",
                json!({"adapter_key": "", "powered": true}),
            ),
            (
                "unknown adapter",
                json!({"adapter_key": "adapter-nobody", "powered": true}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        for powered in [true, false] {
            let params = json!({"adapter_key": attic, "powered": powered, "unknown": 1});
            self.reply(method, &format!("{powered}"), params).await;
        }

        let method = "bluetooth.adapter.operation";
        for (note, params) in [
            ("a list", json!([])),
            ("no operation", json!({"key": study})),
            ("no key", json!({"operation": "set-alias"})),
            (
                "key as null",
                json!({"key": null, "operation": "set-alias"}),
            ),
            (
                "operation as a number",
                json!({"key": study, "operation": 1}),
            ),
            (
                "unknown operation",
                json!({"key": study, "operation": "Set-Alias"}),
            ),
            (
                "unknown adapter before its field",
                json!({"key": "adapter-nobody", "operation": "set-alias"}),
            ),
            ("no alias", json!({"key": study, "operation": "set-alias"})),
            (
                "empty alias",
                json!({"key": study, "operation": "set-alias", "alias": ""}),
            ),
            (
                "discoverable as text",
                json!({"key": study, "operation": "set-discoverable", "discoverable": "on"}),
            ),
            (
                "pairable as null",
                json!({"key": study, "operation": "set-pairable", "pairable": null}),
            ),
            (
                "negative timeout",
                json!({"key": study, "operation": "set-discoverable-timeout", "timeout": -1}),
            ),
            (
                "too large timeout",
                json!({"key": study, "operation": "set-pairable-timeout", "timeout": 1_u64 << 32}),
            ),
            (
                "refused by BlueZ",
                json!({"key": study, "operation": "set-discoverable-timeout", "timeout": 13}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        for (operation, field, value) in [
            ("set-alias", "alias", json!("Study \"é\"")),
            ("set-discoverable", "discoverable", json!(true)),
            ("set-pairable", "pairable", json!(false)),
            ("set-discoverable-timeout", "timeout", json!(u32::MAX)),
            ("set-pairable-timeout", "timeout", json!(0)),
        ] {
            let params = json!({"key": study, "operation": operation, field: value});
            self.reply(method, operation, params).await;
        }

        let method = "bluetooth.adapter.update";
        for (note, params) in [
            ("a list", json!([])),
            ("empty key", json!({"key": "", "changes": {"alias": "a"}})),
            (
                "unknown parameter",
                json!({"key": study, "changes": {"alias": "a"}, "unknown": 1}),
            ),
            ("no changes", json!({"key": study})),
            ("changes as a list", json!({"key": study, "changes": []})),
            ("empty changes", json!({"key": study, "changes": {}})),
            (
                "unknown setting before a wrong one",
                json!({"key": study, "changes": {"alias": 1, "powered": true}}),
            ),
            (
                "alias as null",
                json!({"key": study, "changes": {"pairable_timeout": -1, "alias": null}}),
            ),
            (
                "negative timeout",
                json!({"key": study, "changes": {"pairable_timeout": 1.5, "discoverable_timeout": -1}}),
            ),
            (
                "timeout as a fraction",
                json!({"key": study, "changes": {"pairable_timeout": 1.5}}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        for (note, key, seconds) in [
            ("applied", study.as_str(), 120),
            ("ends in the middle", &study, 13),
            ("unknown adapter", "adapter-nobody", 1),
        ] {
            let changes =
                json!({"pairable_timeout": 0, "alias": "Study", "discoverable_timeout": seconds});
            self.reply(method, note, json!({"key": key, "changes": changes}))
                .await;
        }
    }

    async fn policies(&mut self) {
        let method = "bluetooth.management.update";
        for (note, params) in [
            ("a list", json!([])),
            ("null", json!(null)),
            ("launch state as a number", json!({"launch_state": 1})),
            ("unknown launch state", json!({"launch_state": "sometimes"})),
            ("adapter as null", json!({"preferred_adapter_key": null})),
            ("reconnect as text", json!({"reconnect_on_resume": "yes"})),
            ("trust as a number", json!({"trust_after_pair": 1})),
            ("blocked as null", json!({"show_blocked_devices": null})),
            ("recent as a list", json!({"show_recent_devices": []})),
            ("unknown setting", json!({"weather": true})),
            // The first in the order of the alphabet, not as sent.
            (
                "two wrong ones",
                json!({"weather": true, "launch_state": 1}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        self.reply(method, "nothing", json!({})).await;
        let params = json!({"launch_state": "enable", "reconnect_on_resume": false,
            "trust_after_pair": false, "preferred_adapter_key": "adapter-\"é\"",
            "show_blocked_devices": true, "show_recent_devices": true});
        self.reply(method, "everything", params).await;
        let params = json!({"launch_state": "remember", "trust_after_pair": true,
            "preferred_adapter_key": "", "reconnect_on_resume": true});
        self.reply(method, "back", params).await;

        let method = "bluetooth.device.policy.update";
        let key = self.lantern.clone();
        for (note, mut params) in [
            ("reconnect as text", json!({"reconnect_on_resume": "yes"})),
            ("trust as a number", json!({"trust_after_pair": 0})),
            ("power as a list", json!({"power_on_connect": []})),
            ("services as an object", json!({"wait_for_services": {}})),
            (
                "controls as a number",
                json!({"fast_pair_controls_enabled": 1}),
            ),
            ("unknown route", json!({"audio_route_on_connect": "other"})),
            ("empty profile", json!({"preferred_audio_profile_key": ""})),
            ("unknown setting", json!({"operation": "connect"})),
        ] {
            params["key"] = key.clone().into();
            self.refusal(method, note, params).await;
        }
        for (note, params) in [
            ("a list", json!([])),
            ("no key", json!({"trust_after_pair": 0})),
            (
                "unknown device before its settings",
                json!({"key": NOBODY, "weather": 1}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        let params = json!({"key": key, "reconnect_on_resume": false, "trust_after_pair": false,
            "power_on_connect": false, "wait_for_services": false,
            "fast_pair_controls_enabled": false, "audio_route_on_connect": "switch",
            "preferred_audio_profile_key": "audio-profile-\"é\""});
        self.reply(method, "everything", params).await;
        let params = json!({"key": key, "reconnect_on_resume": null, "trust_after_pair": null,
            "power_on_connect": null, "wait_for_services": null,
            "fast_pair_controls_enabled": null, "audio_route_on_connect": null,
            "preferred_audio_profile_key": null});
        self.reply(method, "cleared", params).await;
        self.reply(method, "nothing", json!({"key": key})).await;
    }

    async fn operations(&mut self) {
        let method = "bluetooth.device.operation";
        let key = self.lantern.clone();
        for (note, params) in [
            ("a list", json!([])),
            ("no operation", json!({"key": key})),
            ("no key", json!({"operation": "connect"})),
            (
                "unknown operation",
                json!({"key": key, "operation": "tickle"}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        let keyboard = self.keyboard.clone();
        self.operation(
            "pair",
            &keyboard,
            json!({}),
            &["pairing", "trusting", "connecting", "resolving-services"],
            "completed",
        )
        .await;
        self.operation_completes(
            "connect with every option",
            json!({"power_on": true, "trust": true, "wait_for_services": true, "unknown": 1}),
            &["trusting", "connecting", "resolving-services"],
        )
        .await;
        self.operation_completes("disconnect", json!({}), &[]).await;
        self.operation_completes(
            "connect without waiting",
            json!({"power_on": null, "trust": null, "wait_for_services": false}),
            &["connecting"],
        )
        .await;
        for (operation, params) in [
            ("set-trusted", json!({"trusted": false})),
            ("set-blocked", json!({"blocked": true})),
            ("set-blocked", json!({"blocked": false})),
            ("set-wake-allowed", json!({"wake_allowed": true})),
            ("set-alias", json!({"alias": "Lantern \"é\""})),
            ("reset-alias", json!({"alias": 1})),
        ] {
            self.operation_completes(operation, params, &[]).await;
        }

        // Each of these is looked at when the operation gets to it, and not before.
        for (note, params, stages) in [
            ("pair power as text", json!({"power_on": "yes"}), &[][..]),
            (
                "pair trust as text",
                json!({"trust_after_pair": "yes"}),
                &[],
            ),
            (
                "pair public key as a number",
                json!({"fast_pair_anti_spoofing_public_key": 1}),
                &[],
            ),
            (
                "pair wrong wait, never looked at, and power",
                json!({"wait_for_services": 1, "power_on": 1}),
                &[],
            ),
            ("connect power as text", json!({"power_on": "yes"}), &[]),
            ("connect trust as text", json!({"trust": "yes"}), &[]),
            (
                "connect wait as text",
                json!({"wait_for_services": "yes"}),
                &["connecting"],
            ),
            ("set-trusted nothing", json!({}), &[]),
            ("set-blocked as null", json!({"blocked": null}), &[]),
            (
                "set-wake-allowed as text",
                json!({"wake_allowed": "yes"}),
                &[],
            ),
            ("set-alias empty", json!({"alias": ""}), &[]),
            (
                "provision-fast-pair key as a number",
                json!({"anti_spoofing_public_key": 1}),
                &[],
            ),
            ("provision-fast-pair", json!({}), &[]),
            (
                "provision-fast-pair with a key",
                json!({"anti_spoofing_public_key": "key"}),
                &[],
            ),
            ("set-multipoint as text", json!({"enabled": "yes"}), &[]),
            ("set-multipoint", json!({"enabled": true}), &[]),
            ("set-noise-control nothing", json!({}), &[]),
            ("set-noise-control", json!({"mode": "off"}), &[]),
            ("set-noise-control unknown", json!({"mode": "loud"}), &[]),
        ] {
            self.operation_fails(note, params, stages).await;
        }
        self.operation("connect nobody", NOBODY, json!({}), &[], "failed")
            .await;
        let bell = self.bell.clone();
        let params = json!({"power_on": false});
        self.operation("connect without power", &bell, params, &[], "failed")
            .await;

        // Every kind of failure.
        for (note, error) in [
            (
                "connect authentication",
                Error::AuthenticationFailed as fn(_) -> _,
            ),
            ("connect timeout", Error::AuthenticationTimeout),
            ("connect gone", Error::DoesNotExist),
            ("connect not ready", Error::NotReady),
            ("connect arguments", Error::InvalidArguments),
            ("connect failed", Error::Failed),
        ] {
            self.connects(Connects::With(error));
            self.operation_fails(note, json!({}), &["connecting"]).await;
        }

        self.connects(Connects::Never);
        let connect = json!({"key": key, "operation": "connect", "wait_for_services": false});
        let answer = parse(&self.caller.call(method, connect.clone()).await);
        let id = answer["data"]["operation"]["request_id"].clone();
        self.event(OPERATION, "started", "").await;
        self.caller.event(OPERATION, "progress").await;
        self.refusal(method, "busy", connect).await;
        let method = "bluetooth.operation.status";
        self.reply(method, "active", json!({"request_id": id}))
            .await;
        let text = self.caller.cancel(&id).await;
        self.keep("reply", "cancel", "operation", &text);
        self.connects(Connects::Well);
        self.reply(method, "ended", json!({"request_id": id})).await;
        for (note, params) in [
            ("a list", json!([])),
            ("nothing", json!({})),
            ("empty", json!({"request_id": ""})),
            ("unknown", json!({"request_id": "operation-nobody"})),
        ] {
            self.refusal(method, note, params).await;
        }
    }

    async fn transfers(&mut self) {
        let method = "bluetooth.obex.send";
        let device = self.lantern.clone();
        let file = self.files.path().join("Star \"chart\" é.txt");
        std::fs::write(&file, "twinkle").unwrap();
        let folder = self.files.path().to_str().unwrap().to_owned();
        let file = file.to_str().unwrap().to_owned();
        let glass = self.bell.clone();
        for (note, params) in [
            ("a list", json!([])),
            ("no path", json!({"device_key": device})),
            ("device as null", json!({"device_key": null, "path": file})),
            (
                "unknown device",
                json!({"device_key": NOBODY, "path": file}),
            ),
            (
                "no such file",
                json!({"device_key": device, "path": "/nowhere/at-all"}),
            ),
            ("a folder", json!({"device_key": device, "path": folder})),
            (
                "refused by obexd",
                json!({"device_key": glass, "path": file}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        let send = json!({"device_key": device, "path": file});
        self.reply(method, "", send.clone()).await;
        self.event(OBEX, "queued", "outgoing").await;
        self.caller.event(OBEX, "queued").await;
        obexd::advance(&self.obexd, 1, "active", 500).await;
        self.event(OBEX, "progress", "outgoing").await;
        obexd::advance(&self.obexd, 1, "suspended", 600).await;
        self.event(OBEX, "progress", "outgoing suspended").await;
        obexd::advance(&self.obexd, 1, "complete", 1000).await;
        self.event(OBEX, "completed", "outgoing").await;

        self.reply(method, "second", send.clone()).await;
        self.caller.event(OBEX, "queued").await;
        self.caller.event(OBEX, "queued").await;
        obexd::advance(&self.obexd, 2, "error", 3).await;
        // A second event with the reason follows, and never arrives: see `on_the_bus`.
        self.event(OBEX, "failed", "outgoing").await;

        let answer = self.reply(method, "third", send).await;
        self.caller.event(OBEX, "queued").await;
        self.caller.event(OBEX, "queued").await;
        let id = &answer["data"]["transfer"]["request_id"];
        let text = self.caller.cancel(id).await;
        self.keep("reply", "cancel", "transfer", &text);

        let method = "bluetooth.obex.respond";
        for (note, params) in [
            ("a list", json!([])),
            ("no answer", json!({"request_id": "obex-incoming-1"})),
            (
                "accept as text",
                json!({"request_id": "obex-incoming-1", "accept": "yes"}),
            ),
            ("no id", json!({"accept": true})),
            (
                "unknown",
                json!({"request_id": "obex-incoming-9", "accept": true}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
    }

    /// obexd asks whether a file may come.
    fn offer(&self, number: u32) -> tokio::task::JoinHandle<zbus::Result<()>> {
        let bus = self.obexd.clone();
        tokio::spawn(async move {
            let transfer: zbus::OwnedObjectPath = obexd::transfer(number).try_into()?;
            call_obex_agent(&bus, "AuthorizePush", &(transfer,)).await
        })
    }
    async fn on_bus(&mut self, bus: &mut OnBus, kind: &str, note: &str) -> Value {
        let text = bus.event(kind).await;
        let name = format!("event {OBEX} {kind} {note}");
        self.transcript.record(name.trim_end().into(), &text);
        parse(&text)
    }

    /// What a caller on the socket does not get for sure, or not at all.
    async fn on_the_bus(&mut self, bus: &Bus) {
        let connection = bus.connection().await;
        let mut on_bus = OnBus::new(&connection).await;
        let text = on_bus.ask("Call", &("bluetooth.snapshot", "{broken")).await;
        self.keep("error", "invalid parameters on the bus", "", &text);
        on_bus.ask("Subscribe", &(vec![OPERATION, OBEX],)).await;

        self.connects(Connects::Never);
        let connect = json!({"key": self.lantern, "operation": "connect"});
        let answer = on_bus
            .ask("Call", &("bluetooth.device.operation", connect.to_string()))
            .await;
        on_bus.event("started").await;
        on_bus.event("progress").await;
        let id = &parse(&answer)["data"]["operation"]["request_id"];
        on_bus.ask("Cancel", &(id.as_str().unwrap(),)).await;
        let text = on_bus.event("cancelled").await;
        self.transcript
            .record(format!("event {OPERATION} cancelled"), &text);
        self.connects(Connects::Well);

        let file = self.files.path().join("star.txt");
        std::fs::write(&file, "twinkle").unwrap();
        let send = json!({"device_key": self.lantern, "path": file}).to_string();
        for (number, end) in [(4, "failed"), (5, "cancelled")] {
            let answer = on_bus
                .ask("Call", &("bluetooth.obex.send", send.as_str()))
                .await;
            on_bus.event("queued").await;
            on_bus.event("queued").await;
            if end == "failed" {
                obexd::advance(&self.obexd, number, "error", 3).await;
                on_bus.event("failed").await;
            } else {
                let id = &parse(&answer)["data"]["transfer"]["request_id"];
                on_bus.ask("Cancel", &(id.as_str().unwrap(),)).await;
            }
            let text = on_bus.event(end).await;
            self.transcript
                .record(format!("event {OBEX} {end} outgoing, on the bus"), &text);
        }

        // No answer names an incoming transfer first, so a caller on the socket never
        // gets these events at all: the framework waits for that answer.
        for (number, accept) in [(101, true), (102, true), (103, false)] {
            let offered = self.offer(number);
            let note = if number == 101 { "" } else { "again" };
            let event = self
                .on_bus(&mut on_bus, "authorization-requested", note)
                .await;
            let params = json!({"request_id": event["data"]["request_id"], "accept": accept});
            self.reply(
                "bluetooth.obex.respond",
                &format!("{accept} {note}"),
                params,
            )
            .await;
            assert_eq!(offered.await.unwrap().is_ok(), accept);
            match number {
                101 => {
                    self.on_bus(&mut on_bus, "queued", "incoming").await;
                    obexd::advance(&self.obexd, number, "active", 1024).await;
                    self.on_bus(&mut on_bus, "progress", "incoming").await;
                    obexd::advance(&self.obexd, number, "complete", 2048).await;
                    self.on_bus(&mut on_bus, "completed", "incoming").await;
                }
                102 => {
                    on_bus.event("queued").await;
                    obexd::advance(&self.obexd, number, "error", 7).await;
                    self.on_bus(&mut on_bus, "failed", "incoming").await;
                    self.on_bus(&mut on_bus, "failed", "incoming with the reason")
                        .await;
                }
                _ => {
                    self.on_bus(&mut on_bus, "cancelled", "incoming, not wanted")
                        .await;
                }
            }
        }
        let offered = self.offer(104);
        on_bus.event("authorization-requested").await;
        call_obex_agent(&self.obexd, "Cancel", &()).await.unwrap();
        self.on_bus(&mut on_bus, "cancelled", "incoming, withdrawn")
            .await;
        assert!(offered.await.unwrap().is_err());
        assert!(self.caller.events.iter().all(|(stream, _)| stream != OBEX));
    }

    async fn audio(&mut self) {
        let device = self.lantern.clone();
        for (method, other) in [
            ("bluetooth.audio.setProfile", "profile_key"),
            ("bluetooth.audio.setDefault", "endpoint_key"),
        ] {
            for (note, params) in [
                ("a list", json!([])),
                ("no device", json!({other: "audio-nothing"})),
                ("only the device", json!({"device_key": device})),
                ("other as null", json!({"device_key": device, other: null})),
                ("remember as null", json!({"remember": null})),
                (
                    "remember as text",
                    json!({"device_key": device, "remember": "yes"}),
                ),
                (
                    "without PipeWire",
                    json!({"device_key": device, other: "audio-nothing", "unknown": 1}),
                ),
                (
                    "to be remembered",
                    json!({"device_key": device, other: "audio-nothing", "remember": true}),
                ),
            ] {
                self.refusal(method, note, params).await;
            }
        }
    }

    /// BlueZ asks its agent, which is the daemon.
    fn ask<B>(&self, method: &'static str, body: B) -> Answer
    where
        B: serde::Serialize + zbus::DynamicType + Send + Sync + 'static,
    {
        ask_agent(&self.bluez, &self.radio, method, body)
    }

    async fn pairing(&mut self) {
        let method = "bluetooth.pairing.respond";
        for (note, params) in [
            ("a list", json!([])),
            ("nothing", json!({})),
            ("no answer", json!({"request_id": "pairing-1"})),
            (
                "accept as text",
                json!({"request_id": "pairing-1", "accept": "yes"}),
            ),
            ("id as a number", json!({"request_id": 1, "accept": true})),
            (
                "unknown",
                json!({"request_id": "pairing-0", "accept": true}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        let path = || zbus::OwnedObjectPath::try_from(bluez::device(bluez::STUDY, "02")).unwrap();

        let answer = self.ask("RequestPinCode", (path(),));
        let id = self.prompt("pin-code").await;
        self.reply("bluetooth.requests.snapshot", "with a prompt", json!({}))
            .await;
        for (note, value) in [
            ("PIN missing", json!(null)),
            ("PIN as a number", json!(1234)),
            ("PIN empty", json!("")),
            ("PIN too long", json!("é".repeat(17))),
        ] {
            let params = json!({"request_id": id, "accept": true, "value": value});
            self.refusal(method, note, params).await;
        }
        let params = json!({"request_id": id, "accept": true, "value": "é1"});
        self.reply(method, "accepted", params.clone()).await;
        self.event(PAIRING, "answered", "accepted").await;
        assert_eq!(answer.await.unwrap().unwrap(), "é1");
        self.refusal(method, "answered already", params).await;

        let answer = self.ask("RequestPasskey", (path(),));
        let id = self.prompt("passkey").await;
        for (note, value) in [
            ("passkey missing", json!({})),
            ("passkey with a letter", json!("12x")),
            ("passkey too long", json!("1234567")),
        ] {
            let params = json!({"request_id": id, "accept": true, "value": value});
            self.refusal(method, note, params).await;
        }
        let params = json!({"request_id": id, "accept": true, "value": "000123"});
        self.caller.call(method, params).await;
        self.caller.event(PAIRING, "answered").await;
        assert_eq!(answer.await.unwrap().unwrap(), "123");

        let answer = self.ask("RequestConfirmation", (path(), 4711_u32));
        let id = self.prompt("confirmation").await;
        let params = json!({"request_id": id, "accept": false, "value": 1});
        self.reply(method, "rejected", params).await;
        self.event(PAIRING, "answered", "rejected").await;
        assert!(answer.await.unwrap().is_err());

        let answer = self.ask("RequestAuthorization", (path(),));
        self.prompt("authorization").await;
        self.ask("Cancel", ()).await.unwrap().unwrap();
        self.event(PAIRING, "cancelled", "by BlueZ").await;
        assert!(answer.await.unwrap().is_err());

        let service = "0000110b-0000-1000-8000-00805f9b34fb";
        let answer = self.ask("AuthorizeService", (path(), service));
        let id = self.prompt("service-authorization").await;
        let params = json!({"request_id": id, "accept": true});
        self.caller.call(method, params).await;
        self.caller.event(PAIRING, "answered").await;
        answer.await.unwrap().unwrap();

        let shown = self.ask("DisplayPinCode", (path(), "0420"));
        shown.await.unwrap().unwrap();
        self.event(PAIRING, "display", "display-pin").await;
        self.reply("bluetooth.requests.snapshot", "with a display", json!({}))
            .await;
        self.ask("Cancel", ()).await.unwrap().unwrap();
        self.event(PAIRING, "cancelled", "display-pin").await;
        let shown = self.ask("DisplayPasskey", (path(), 42_u32, 3_u16));
        shown.await.unwrap().unwrap();
        self.event(PAIRING, "display", "display-passkey").await;
    }

    async fn prompt(&mut self, kind: &str) -> String {
        let event = self.event(PAIRING, "requested", kind).await;
        assert_eq!(event["data"]["kind"], kind);
        // A device that is not paired is named here first.
        self.keyboard = event["data"]["device_key"].as_str().unwrap().into();
        event["data"]["request_id"].as_str().unwrap().into()
    }

    async fn scans(&mut self) {
        let method = "bluetooth.scan";
        let (study, attic) = (self.study().await, self.attic().await);
        for (note, params) in [
            ("enabled as null", json!({"enabled": null})),
            ("enabled as text", json!({"enabled": "yes"})),
            ("adapter as a number", json!({"adapter_key": 1})),
            ("timeout as null", json!({"timeout_ms": null})),
            ("negative timeout", json!({"timeout_ms": -1})),
            ("timeout as text", json!({"timeout_ms": "1"})),
            (
                "stop: id as a number",
                json!({"enabled": false, "request_id": 1}),
            ),
            (
                "stop: nothing runs",
                json!({"enabled": false, "timeout_ms": null}),
            ),
            ("unknown adapter", json!({"adapter_key": "adapter-nobody"})),
            ("without power", json!({"adapter_key": attic})),
        ] {
            self.refusal(method, note, params).await;
        }
        // Everything has its default, and a list has no fields.
        self.reply(method, "a list", json!([])).await;
        self.event(SCAN, "started", "").await;
        // A device that is not paired is only seen while it is heard.
        let glass = bluez::device(bluez::STUDY, "03");
        let server = self.bluez.object_server();
        let device = server.interface::<_, bluez::Device>(glass).await.unwrap();
        device.get().await.heard(device.signal_emitter()).await;
        self.caller
            .until("bluetooth.snapshot", |it| {
                let devices = it["data"]["snapshot"]["devices"].as_array().unwrap();
                devices.iter().any(|it| it["name"] == "Glass Speaker")
            })
            .await;
        self.reply("bluetooth.snapshot", "with a device in the air", json!({}))
            .await;
        self.reply("bluetooth.requests.snapshot", "with a scan", json!({}))
            .await;
        self.reply(method, "stopped", json!({"enabled": false}))
            .await;
        self.event(SCAN, "cancelled", "").await;

        let params = json!({"adapter_key": study, "enabled": true, "timeout_ms": 0});
        self.reply(method, "of one adapter", params).await;
        self.event(SCAN, "started", "of one adapter").await;
        self.event(SCAN, "completed", "").await;

        let params = json!({"adapter_key": study, "timeout_ms": 60_000});
        let answer = parse(&self.caller.call(method, params).await);
        self.caller.event(SCAN, "started").await;
        let id = &answer["data"]["scan"]["request_id"];
        let stop = json!({"enabled": false, "request_id": id});
        self.reply(method, "stopped by its id", stop).await;
        self.caller.event(SCAN, "cancelled").await;

        let params = json!({"adapter_key": study, "timeout_ms": u64::MAX});
        let answer = parse(&self.caller.call(method, params).await);
        self.caller.event(SCAN, "started").await;
        let id = &answer["data"]["scan"]["request_id"];
        let text = self.caller.cancel(id).await;
        self.keep("reply", "cancel", "scan", &text);

        // An adapter that says it scans, and does not.
        let power = json!({"adapter_key": attic, "powered": true});
        self.caller.call("bluetooth.setPowered", power).await;
        self.refusal(method, "without a scan", json!({"adapter_key": attic}))
            .await;
    }

    /// The adapter is pulled out, and BlueZ ends.
    async fn endings(&mut self) {
        self.operation_completes("remove", json!({}), &[]).await;
        let study = self.study().await;
        let params = json!({"adapter_key": study, "timeout_ms": 1_000});
        let answer = parse(&self.caller.call("bluetooth.scan", params).await);
        self.caller.event(SCAN, "started").await;
        self.bluez
            .object_server()
            .remove::<bluez::Adapter, _>(bluez::STUDY)
            .await
            .unwrap();
        self.event(SCAN, "failed", "").await;
        let id = &answer["data"]["scan"]["request_id"];
        let stop = json!({"enabled": false, "request_id": id});
        self.refusal("bluetooth.scan", "stop: no adapter", stop)
            .await;

        // A display ends with the next question, so only the question is open.
        let path = zbus::OwnedObjectPath::try_from(bluez::device(bluez::ATTIC, "04")).unwrap();
        let answer = self.ask("RequestAuthorization", (path,));
        self.caller
            .until("bluetooth.requests.snapshot", |it| {
                let open = it["data"]["requests"]["pairing"]["active"].as_array();
                open.is_some_and(|open| open.len() == 1 && open[0]["kind"] == "authorization")
            })
            .await;
        self.caller
            .events
            .retain(|(stream, _)| ![CHANGED, PAIRING].contains(&stream.as_str()));
        self.bluez.release_name("org.bluez").await.unwrap();
        self.event(PAIRING, "cancelled", "without BlueZ").await;
        assert!(answer.await.unwrap().is_err());
        self.caller
            .until("bluetooth.snapshot", |it| it["ok"] == false)
            .await;
        self.refusal("bluetooth.snapshot", "without BlueZ", json!({}))
            .await;
        // The states before it were published while BlueZ was still there.
        let text = loop {
            let events = &mut self.caller.events;
            let at = events.iter().position(|(stream, _)| stream == CHANGED);
            match at.and_then(|at| events.remove(at)) {
                Some((_, text)) if parse(&text)["event"] == "unavailable" => break text,
                Some(_) => {}
                None => {
                    let line = self.caller.line().await;
                    self.caller.keep(&line);
                }
            }
        };
        self.transcript
            .record(format!("event {CHANGED} unavailable"), &text);
        let note = "without BlueZ";
        for (method, params) in [
            ("bluetooth.setPowered", json!({"powered": true})),
            ("bluetooth.scan", json!({})),
            (
                "bluetooth.obex.send",
                json!({"device_key": "a", "path": "b"}),
            ),
            (
                "bluetooth.adapter.operation",
                json!({"key": study, "operation": "set-alias"}),
            ),
            // Not looked at before BlueZ is there.
            ("bluetooth.management.update", json!({"weather": true})),
            (
                "bluetooth.device.policy.update",
                json!({"key": "a", "weather": true}),
            ),
        ] {
            self.refusal(method, note, params).await;
        }
        self.operation_fails("connect without BlueZ", json!({}), &[])
            .await;
    }
}

/// The same service, over D-Bus.
struct OnBus {
    daemon: zbus::Proxy<'static>,
    events: zbus::proxy::SignalStream<'static>,
}

impl OnBus {
    async fn new(connection: &Connection) -> Self {
        let daemon = zbus::Proxy::new_owned(
            connection.clone(),
            "org.laufan.BluetoothDaemon",
            "/org/laufan/BluetoothDaemon",
            "org.laufan.BluetoothDaemon2",
        )
        .await
        .unwrap();
        let events = daemon.receive_signal("Event").await.unwrap();
        Self { daemon, events }
    }
    async fn ask<B>(&self, method: &str, body: &B) -> String
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        self.daemon.call(method, body).await.unwrap()
    }
    async fn event(&mut self, kind: &str) -> String {
        let event = tokio::time::timeout(Duration::from_secs(20), self.events.next()).await;
        let (_, text): (String, String) = event.unwrap().unwrap().body().deserialize().unwrap();
        assert_eq!(parse(&text)["event"], kind, "{text}");
        text
    }
}

type Answer = tokio::task::JoinHandle<zbus::Result<String>>;

fn ask_agent<B>(bluez: &Connection, radio: &Radio, method: &'static str, body: B) -> Answer
where
    B: serde::Serialize + zbus::DynamicType + Send + Sync + 'static,
{
    let (name, path) = radio.agent.lock().unwrap().clone().unwrap();
    let bluez = bluez.clone();
    tokio::spawn(async move {
        let interface = Some("org.bluez.Agent1");
        let answer = bluez
            .call_method(Some(name.as_str()), path, interface, method, &body)
            .await?;
        // A PIN is a string, a passkey a number, and a yes nothing.
        let body = answer.body();
        Ok(match body.signature().to_string().as_str() {
            "s" => body.deserialize::<String>()?,
            "u" => body.deserialize::<u32>()?.to_string(),
            _ => String::new(),
        })
    })
}

async fn call_obex_agent<B>(bus: &Connection, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let path = "/org/laufan/BluetoothDaemon/ObexAgent";
    let name = Some("org.laufan.BluetoothDaemon");
    bus.call_method(name, path, Some("org.bluez.obex.Agent1"), method, body)
        .await?;
    Ok(())
}

fn adapter(snapshot: &Value, address: &str) -> String {
    let adapters = snapshot["data"]["snapshot"]["adapters"].as_array().unwrap();
    let adapter = adapters.iter().find(|it| it["address"] == address).unwrap();
    adapter["key"].as_str().unwrap().into()
}

/// The daemon's program with nothing of the host in its environment.
fn program(bus: &Bus, home: &Path, command: &str) -> Command {
    let built = env!("CARGO_BIN_EXE_bt-daemon").into();
    let mut program = Command::new(std::env::var_os("BT_WIRE_PROGRAM").unwrap_or(built));
    program
        .arg(command)
        .env_clear()
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("BT_DAEMON_STATE_DIR", home.join("state"))
        .env("BT_DAEMON_DOWNLOAD_DIR", home.join("downloads"))
        .env("BT_DAEMON_FAST_PAIR_METADATA", home.join("no-models.json"))
        .env("BT_DAEMON_OBEX_INCOMING", "1")
        .env("PIPEWIRE_REMOTE", "bt-daemon-test-no-server")
        .env(
            "RUST_LOG",
            std::env::var("RUST_LOG").unwrap_or("off".into()),
        )
        .stdout(Stdio::null());
    program
}

#[tokio::test]
async fn every_message_keeps_its_exact_text_on_the_socket() {
    let files = tempfile::tempdir().unwrap();
    std::fs::set_permissions(files.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let home = files.path().canonicalize().unwrap();
    let bus = Bus::new();
    let radio = Radio {
        connects: Arc::new(Mutex::new(Connects::Well)),
        agent: Arc::default(),
        held: Default::default(),
    };
    let bluez = bluez::start(&bus, &radio).await;
    let obexd = obexd::start(&bus).await;
    let _daemon = Process(program(&bus, &home, "daemon").spawn().unwrap());
    let mut caller = Caller::new(&home).await;
    caller
        .until("bluetooth.snapshot", |it| it["ok"] == true)
        .await;
    caller
        .until("bluetooth.audio.snapshot", |it| {
            it["error"]["code"] != "snapshot-loading"
        })
        .await;
    let snapshot = parse(&caller.call("bluetooth.snapshot", json!({})).await);
    let device = |address: &str| -> String {
        let devices = snapshot["data"]["snapshot"]["devices"].as_array().unwrap();
        let device = devices.iter().find(|it| it["address"] == address).unwrap();
        device["key"].as_str().unwrap().into()
    };
    let mut story = Story {
        lantern: device("02:00:00:00:00:01"),
        keyboard: String::new(),
        bell: device("02:00:00:00:00:04"),
        transcript: Transcript::default(),
        caller,
        radio,
        bluez,
        obexd,
        files,
    };
    story.reading().await;
    story.refused_by_the_line().await;
    story.adapters().await;
    story.policies().await;
    story.pairing().await;
    story.operations().await;
    story.transfers().await;
    story.on_the_bus(&bus).await;
    story.audio().await;
    story.scans().await;
    story.endings().await;
    story.transcript.check(FROZEN, "BT_WIRE_RECORD");
}
