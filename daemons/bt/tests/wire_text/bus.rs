//! What the first frozen text does not come past: the events of every stream as D-Bus
//! carries them, parameters that are no JSON or too large, `probe-bluez`, and operations
//! that ask a provider. Taken from the daemon before its messages had types, like the first
//! text; nothing here may be recorded again without changing the wire.
//!
//! `BT_WIRE_RECORD_BUS=<file>` writes what was sent instead of comparing it, and
//! `BT_WIRE_PROGRAM=<file>` asks another build of the daemon.
use super::*;

const FROZEN_ON_THE_BUS: &str = include_str!("../../test_support/wire-bus-v2.txt");
const METHODS: &[&str] = &[
    "bluetooth.protocol.describe",
    "bluetooth.snapshot",
    "bluetooth.setPowered",
    "bluetooth.scan",
    "bluetooth.adapter.operation",
    "bluetooth.adapter.update",
    "bluetooth.management.update",
    "bluetooth.device.policy.update",
    "bluetooth.obex.snapshot",
    "bluetooth.obex.send",
    "bluetooth.obex.respond",
    "bluetooth.audio.snapshot",
    "bluetooth.audio.setProfile",
    "bluetooth.audio.setDefault",
    "bluetooth.requests.snapshot",
    "bluetooth.operation.status",
    "bluetooth.device.operation",
    "bluetooth.pairing.respond",
];

/// Everything here is asked and told on D-Bus.
struct OnlyBus {
    transcript: Transcript,
    bus: OnBus,
    events: VecDeque<(String, String)>,
    bluez: Connection,
    radio: Radio,
}

impl OnlyBus {
    async fn answer(&mut self, kind: &str, method: &str, note: &str, params: &str) -> Value {
        let text = self.bus.ask("Call", &(method, params)).await;
        let value = parse(&text);
        assert_eq!(value["ok"], kind == "reply", "{method} {note}: {text}");
        self.transcript
            .record(format!("{kind} {method} {note}"), &text);
        value
    }

    /// The next event of a stream that is as expected. The others of that stream are passed
    /// over: how often a state is told depends on timing.
    async fn told(&mut self, stream: &str, expected: impl Fn(&Value) -> bool) -> (Value, String) {
        loop {
            while let Some(at) = self.events.iter().position(|(it, _)| it == stream) {
                let (_, text) = self.events.remove(at).unwrap();
                let event = parse(&text);
                if expected(&event) {
                    return (event, text);
                }
            }
            let signal = tokio::time::timeout(Duration::from_secs(20), self.bus.events.next());
            let signal = signal.await.expect("an event in time").unwrap();
            self.events.push_back(signal.body().deserialize().unwrap());
        }
    }

    async fn event(&mut self, stream: &str, kind: &str, note: &str) -> Value {
        let (event, text) = self.told(stream, |_| true).await;
        assert_eq!(event["event"], kind, "{text}");
        let name = format!("event {stream} {kind} {note}");
        self.transcript.record(name.trim_end().into(), &text);
        event
    }

    async fn numbers(&mut self, study: &str) {
        for (note, text) in [
            ("no JSON", "{broken"),
            ("two values", "{} {}"),
            ("nothing", ""),
        ] {
            for method in METHODS {
                self.answer("error", method, note, text).await;
            }
        }
        let past_u64 = "18446744073709551616";
        for (note, value) in [
            ("one past the bound", "4294967296"),
            ("past every bound", past_u64),
            ("a fraction", "1.0"),
        ] {
            for timeout in ["discoverable_timeout", "pairable_timeout"] {
                let params = format!(r#"{{"key":"{study}","changes":{{"{timeout}":{value}}}}}"#);
                let note = format!("{timeout} {note}");
                self.answer("error", "bluetooth.adapter.update", &note, &params)
                    .await;
                let operation = format!("set-{}", timeout.replace('_', "-"));
                let params =
                    format!(r#"{{"key":"{study}","operation":"{operation}","timeout":{value}}}"#);
                self.answer("error", "bluetooth.adapter.operation", &note, &params)
                    .await;
            }
        }
        let largest = format!(r#"{{"key":"{study}","changes":{{"pairable_timeout":4294967295}}}}"#);
        self.answer("reply", "bluetooth.adapter.update", "the bound", &largest)
            .await;
        for (note, value) in [("past every bound", past_u64), ("a fraction", "1500.0")] {
            let params = format!(r#"{{"adapter_key":"{study}","timeout_ms":{value}}}"#);
            self.answer("error", "bluetooth.scan", note, &params).await;
        }
    }

    async fn scans(&mut self, study: &str) {
        let scan = |timeout| format!(r#"{{"adapter_key":"{study}","timeout_ms":{timeout}}}"#);
        let reply = self
            .answer("reply", "bluetooth.scan", "too short", &scan("0"))
            .await;
        assert_eq!(reply["data"]["scan"]["timeout_ms"], 1_000);
        self.event(SCAN, "started", "").await;
        self.event(SCAN, "completed", "").await;
        for timeout in ["999999", "18446744073709551615"] {
            let reply = self
                .answer("reply", "bluetooth.scan", "too long", &scan(timeout))
                .await;
            assert_eq!(reply["data"]["scan"]["timeout_ms"], 60_000);
            self.event(SCAN, "started", "").await;
            let id = reply["data"]["scan"]["request_id"].as_str().unwrap();
            let text = self.bus.ask("Cancel", &(id,)).await;
            self.transcript.record("reply cancel scan".into(), &text);
            self.event(SCAN, "cancelled", "").await;
        }
    }

    async fn pairing(&mut self) {
        let path = || zbus::OwnedObjectPath::try_from(bluez::device(bluez::STUDY, "01")).unwrap();
        let method = "bluetooth.pairing.respond";
        for (end, params) in [
            ("answered", r#""accept":true"#),
            ("answered", r#""accept":false"#),
            ("cancelled", ""),
        ] {
            let asked = ask_agent(
                &self.bluez,
                &self.radio,
                "RequestConfirmation",
                (path(), 7_u32),
            );
            let prompt = self.event(PAIRING, "requested", "").await;
            if end == "answered" {
                let id = prompt["data"]["request_id"].as_str().unwrap();
                let params = format!(r#"{{"request_id":"{id}",{params}}}"#);
                self.answer("reply", method, "", &params).await;
            } else {
                let cancelled = ask_agent(&self.bluez, &self.radio, "Cancel", ());
                cancelled.await.unwrap().unwrap();
            }
            self.event(PAIRING, end, params).await;
            let _ = asked.await.unwrap();
        }
        let shown = ask_agent(&self.bluez, &self.radio, "DisplayPinCode", (path(), "0420"));
        shown.await.unwrap().unwrap();
        self.event(PAIRING, "display", "").await;
    }

    /// The providers are there, and none of them has a channel to the device.
    async fn operations(&mut self, lantern: &str) {
        for (note, end, params) in [
            ("connect", "completed", r#""operation":"connect""#),
            ("no mode", "failed", r#""operation":"set-noise-control""#),
            (
                "mode as null",
                "failed",
                r#""operation":"set-noise-control","mode":null"#,
            ),
            (
                "mode as a number",
                "failed",
                r#""operation":"set-noise-control","mode":1"#,
            ),
            (
                "mode empty",
                "failed",
                r#""operation":"set-noise-control","mode":"""#,
            ),
            (
                "mode unknown",
                "failed",
                r#""operation":"set-noise-control","mode":"loud""#,
            ),
            (
                "mode",
                "failed",
                r#""operation":"set-noise-control","mode":"off""#,
            ),
            ("no choice", "failed", r#""operation":"set-multipoint""#),
            (
                "choice",
                "failed",
                r#""operation":"set-multipoint","enabled":true"#,
            ),
            (
                "key as a number",
                "failed",
                r#""operation":"provision-fast-pair","anti_spoofing_public_key":1"#,
            ),
            (
                "key",
                "failed",
                r#""operation":"provision-fast-pair","anti_spoofing_public_key":"AA==""#,
            ),
        ] {
            let params = format!(r#"{{"key":"{lantern}",{params}}}"#);
            self.answer("reply", "bluetooth.device.operation", note, &params)
                .await;
            loop {
                let (event, text) = self.told(OPERATION, |_| true).await;
                let kind = event["event"].as_str().unwrap();
                self.transcript
                    .record(format!("event {OPERATION} {kind} {note}"), &text);
                if kind == end {
                    break;
                }
                assert!(["queued", "started", "progress"].contains(&kind), "{text}");
            }
        }
    }
}

#[tokio::test]
async fn what_d_bus_carries_keeps_its_exact_text() {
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
    let mut transcript = Transcript::default();

    let mut probe = program(&bus, &home, "probe-bluez");
    probe.stdout(Stdio::piped());
    // BlueZ is made up on this thread.
    let probe = tokio::task::spawn_blocking(move || probe.output()).await;
    let probe = probe.unwrap().unwrap();
    assert!(probe.status.success());
    let text = String::from_utf8(probe.stdout).unwrap();
    assert_eq!(parse(&text)["ok"], true, "{text}");
    transcript.record("probe-bluez".into(), &text.replace('\n', "\\n"));

    // Only now: the probe has shown the providers that are not there.
    let profiles = profiles::Profiles::default();
    bluez
        .object_server()
        .at("/org/bluez", profiles)
        .await
        .unwrap();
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
    let study = adapter(&snapshot, "02:00:00:00:00:A0");
    let devices = snapshot["data"]["snapshot"]["devices"].as_array().unwrap();
    let lantern = devices
        .iter()
        .find(|it| it["address"] == "02:00:00:00:00:01");
    let lantern = lantern.unwrap()["key"].as_str().unwrap();

    let connection = bus.connection().await;
    let mut story = OnlyBus {
        transcript,
        bus: OnBus::new(&connection).await,
        events: VecDeque::new(),
        bluez,
        radio,
    };
    let streams = vec![CHANGED, PAIRING, OPERATION, SCAN, OBEX, AUDIO];
    let text = story.bus.ask("Subscribe", &(streams,)).await;
    story.transcript.record("reply subscribe".into(), &text);
    story.event(CHANGED, "subscribed", "").await;
    story.event(AUDIO, "unavailable", "").await;
    story.numbers(&study).await;
    let rename = format!(r#"{{"key":"{study}","changes":{{"alias":"Loft"}}}}"#);
    story
        .answer("reply", "bluetooth.adapter.update", "alias", &rename)
        .await;
    let renamed = |it: &Value| it["data"]["snapshot"]["adapters"][0]["alias"] == "Loft";
    let (_, text) = story.told(CHANGED, renamed).await;
    story
        .transcript
        .record(format!("event {CHANGED} changed"), &text);
    story.scans(&study).await;
    story.pairing().await;
    story.operations(lantern).await;
    story.bluez.release_name("org.bluez").await.unwrap();
    let gone = |it: &Value| it["event"] == "unavailable";
    let (_, text) = story.told(CHANGED, gone).await;
    story
        .transcript
        .record(format!("event {CHANGED} unavailable"), &text);
    story
        .transcript
        .check(FROZEN_ON_THE_BUS, "BT_WIRE_RECORD_BUS");
}
