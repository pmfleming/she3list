//! The messages a made-up BlueZ cannot bring about: a snapshot with every field,
//! audio devices, lost events, and the refusals of a daemon that is full.
//!
//! `tests/wire_text` takes the rest from the running daemon. Both compare the exact
//! text, key order included, with what the daemon sent before its messages had
//! types. Nothing here may be recorded again without changing the wire.
use std::sync::Arc;

use bt_api::{
    audio::{DefaultRouteOutcome, Device},
    events::Event,
    fixtures::FROZEN_FORCED_TEXT,
    model::Snapshot,
    replies::{ErrorCode, Refusal, answer, refused},
    stream,
};
use serde_json::{Value, json};
use shelllist_daemon_tokio::BroadcastEvent;

use super::{
    TestBackend,
    adapter::{Effects, update},
    daemon,
};
use crate::daemon::{
    BluetoothDaemon, Published, SharedSnapshot, audio, nameless,
    subscription::{self, Named, SharedAudio},
};

const EPOCH: &str = "00000000-0000-4000-8000-000000000001";
const EPOCH_BEFORE: &str = "00000000-0000-4000-8000-000000000002";

/// The same events as D-Bus carries them: the keys outside `data` are in another order.
const FROZEN_ON_THE_BUS: &str = include_str!("../../../test_support/wire-forced-bus-v2.txt");

#[derive(Default)]
struct Transcript {
    socket: Vec<String>,
    bus: Vec<String>,
}

impl Transcript {
    fn keep(&mut self, name: &str, message: &Value) {
        self.socket.push(format!("{name}\t{message}"));
    }

    fn event(&mut self, note: &str, stream: &str, named: Named) {
        self.event_of(note, stream, named, ("", ""));
    }

    /// `own` is a random identity in the event, and what stands for it.
    fn event_of(&mut self, note: &str, stream: &str, named: Named, own: (&str, &str)) {
        let (name, data) = named;
        let event = Event::new(stream, &name, "subscription-1", data);
        let line = |text: String| match own {
            ("", _) => format!("event {stream} {note}\t{text}"),
            (own, steady) => format!("event {stream} {note}\t{}", text.replace(own, steady)),
        };
        self.bus.push(line(event.clone().into_bus_text()));
        self.socket.push(line(event.into_value().to_string()));
    }

    fn check(&self) {
        if let Some(path) = std::env::var_os("BT_WIRE_RECORD") {
            std::fs::write(path, self.socket.join("\n") + "\n").unwrap();
            return;
        }
        for (sent, frozen) in [
            (&self.socket, FROZEN_FORCED_TEXT),
            (&self.bus, FROZEN_ON_THE_BUS),
        ] {
            let frozen = frozen.lines().collect::<Vec<_>>();
            for (message, frozen) in sent.iter().zip(&frozen) {
                assert_eq!(message, frozen);
            }
            assert_eq!(sent.len(), frozen.len());
        }
    }
}

/// A daemon state at a fixed place, so that the text holds no random epoch.
fn state<T>(value: T) -> Published<T> {
    Published::marked(value, EPOCH, 7, None)
}

async fn call(daemon: &BluetoothDaemon, method: &str, params: Value) -> Value {
    daemon
        .dispatch_call(method, params, Some(":owner"), None)
        .await
}

fn device(changes: Value) -> Value {
    let mut device = json!({
        "key": "device-lantern", "adapter_key": "adapter-study",
        "name": "Paper Lantern", "alias": "Lantern \"é\"", "remote_name": null,
        "device_type": "Bluetooth device", "address": "02:00:00:00:00:01",
        "address_type": "public", "icon": null, "modalias": null,
        "paired": false, "bonded": null, "connected": false, "trusted": false,
        "blocked": false, "wake_allowed": null, "legacy_pairing": false,
        "services_resolved": false, "uuids": [], "services": [],
        "icon_id": "bluetooth", "battery": [], "battery_live": false,
        "battery_last_known": false, "components": [], "rssi": null,
        "signal_strength": null, "signal_level": null, "signal_live": false,
        "present": false, "last_seen_ms": null,
        "policy": {
            "reconnect_on_resume": true, "trust_after_pair": true, "power_on_connect": true,
            "wait_for_services": true, "fast_pair_controls_enabled": true,
            "audio_route_on_connect": "keep", "preferred_audio_profile_key": null
        },
        "capabilities": {
            "can_pair": true, "can_connect": false, "can_disconnect": false,
            "can_remove": true, "can_trust": true, "can_block": true, "can_wake": false,
            "can_rename": true, "can_send_file": false, "can_provision_fast_pair": false,
            "can_set_multipoint": false, "can_set_noise_control": false,
            "unsupported_reasons": {}
        }
    });
    for (field, value) in changes.as_object().unwrap() {
        device[field] = value.clone();
    }
    device
}

fn snapshot(devices: &[Value]) -> Snapshot {
    serde_json::from_value(json!({
        "radio": {
            "available": true, "operational": true, "powered": true, "adapter_count": 2,
            "rfkill_present": true, "soft_blocked": false, "hard_blocked": true
        },
        "management": {
            "version": 1, "launch_state": "enable", "reconnect_on_resume": false,
            "trust_after_pair": false, "preferred_adapter_key": "adapter-study",
            "show_blocked_devices": true, "show_recent_devices": true
        },
        "adapters": [
            {
                "key": "adapter-study", "name": "hci0", "alias": "Study",
                "address": "02:00:00:00:00:A0", "address_type": "public", "powered": true,
                "discovering": true, "discoverable": true, "pairable": true,
                "discoverable_timeout": 180, "pairable_timeout": u32::MAX,
                "modalias": "usb:vFFFFp0001d0001"
            },
            {
                "key": "adapter-attic", "name": "hci1", "alias": "Attic",
                "address": "02:00:00:00:00:A1", "address_type": "random", "powered": false,
                "discovering": false, "discoverable": false, "pairable": false,
                "discoverable_timeout": 0, "pairable_timeout": 0, "modalias": null
            }
        ],
        "devices": devices
    }))
    .unwrap()
}

/// One device with every field there is, and one with none that may be left out.
fn every_field() -> Snapshot {
    let modes = json!(["transparent", "adaptive", "off", "noise-cancelling"]);
    snapshot(&[
        device(json!({
            "key": "device-buds", "name": "Moth Buds", "alias": "Moth Buds",
            "remote_name": "Moth Buds", "device_type": "Earbuds",
            "address": "02:00:00:00:00:02", "icon": "audio-headset",
            "modalias": "bluetooth:vFFFFp0002d0002", "icon_id": "earbuds",
            "paired": true, "bonded": true, "connected": true, "trusted": true,
            "wake_allowed": true,
            "last_disconnect": {
                "reason": "timeout", "message": "Connection timeout", "observed_at_ms": 1_800_000_000_000_u64
            },
            "services_resolved": true,
            "uuids": ["0000110b-0000-1000-8000-00805f9b34fb"],
            "services": [{"uuid": "0000110b-0000-1000-8000-00805f9b34fb", "label": "Audio Sink"}],
            "battery": [
                {
                    "id": "left", "label": "Left", "component": "left", "percentage": 70,
                    "charging": true, "source": "made-up", "confidence": "vendor"
                },
                {
                    "id": "aggregate", "label": "Battery", "component": "main", "percentage": 100,
                    "source": "bluez", "confidence": "standard"
                }
            ],
            "battery_live": true, "battery_last_known": true,
            "components": ["left", "right", "case"],
            "model_id": "0a0b0c",
            "fast_pair": {
                "model_id": "0a0b0c",
                "advertised_capabilities": {"le_audio_sharing": true, "factory_new": false},
                "ble_address": "02:00:00:00:00:03", "controls_available": true,
                "authenticated_controls": true, "account_key_available": true,
                "provisioning_available": true, "provisioning_reason": "made up",
                "trusted_model_name": "Moth Buds",
                "multipoint": {
                    "version": 260, "supported": true, "configurable": true, "enabled": false,
                    "audio_switch_enabled": true
                },
                "noise_control": {
                    "version": 1, "available_modes": modes, "settable_modes": ["off"],
                    "active_mode": "off"
                },
                "last_switch": {
                    "reason": "media", "target": "this-device", "target_name": "Study",
                    "observed_at_ms": 5
                },
                "audio_switch_seeker_supported": true
            },
            "noise_control": {
                "source": "made-up", "available_modes": modes, "settable_modes": modes,
                "active_mode": "adaptive"
            },
            "rssi": -4, "rssi_kind": "bredr-relative", "signal_strength": 80, "signal_level": 3,
            "signal_live": true, "present": true, "last_seen_ms": 1_800_000_000_001_u64,
            "policy": {
                "reconnect_on_resume": false, "trust_after_pair": false,
                "power_on_connect": false, "wait_for_services": false,
                "fast_pair_controls_enabled": false, "audio_route_on_connect": "switch",
                "preferred_audio_profile_key": "audio-profile-high"
            },
            "capabilities": {
                "can_pair": false, "can_connect": false, "can_disconnect": true,
                "can_remove": true, "can_trust": true, "can_block": true, "can_wake": true,
                "can_rename": true, "can_send_file": true, "can_provision_fast_pair": true,
                "can_set_multipoint": true, "can_set_noise_control": true,
                "unsupported_reasons": {"pair": "Device is already paired", "connect": "Device is already connected"}
            }
        })),
        device(json!({
            "fast_pair": {
                "model_id": null, "advertised_capabilities": null, "ble_address": null,
                "controls_available": false, "authenticated_controls": false,
                "account_key_available": false, "provisioning_available": false,
                "provisioning_reason": null, "trusted_model_name": null, "multipoint": null,
                "noise_control": null, "last_switch": null, "audio_switch_seeker_supported": false
            },
            "noise_control": {
                "source": "made-up", "available_modes": [], "settable_modes": [], "active_mode": null
            },
            "rssi": -60, "rssi_kind": "dbm"
        })),
        device(json!({})),
    ])
}

fn every_reason() -> Snapshot {
    let reasons = [
        "unknown",
        "timeout",
        "local",
        "remote",
        "authentication",
        "suspend",
    ];
    snapshot(&reasons.map(|reason| {
        device(json!({
            "last_disconnect": {"reason": reason, "message": "", "observed_at_ms": 0}
        }))
    }))
}

fn audio_devices() -> Vec<Device> {
    serde_json::from_value(json!([
        {
            "device_key": "device-buds", "active_profile_key": "audio-profile-high",
            "profiles": [
                {
                    "key": "audio-profile-high", "label": "High \"fidelity\" é",
                    "mode": "high-fidelity", "codec": "AAC", "available": true, "priority": 100
                },
                {
                    "key": "audio-profile-off", "label": "Off", "mode": "off", "codec": null,
                    "available": false, "priority": -1
                }
            ],
            "endpoints": [
                {
                    "key": "audio-endpoint-out", "kind": "sink", "codec": "AAC", "ready": true,
                    "state": "running", "is_default": true
                },
                {
                    "key": "audio-endpoint-in", "kind": "source", "codec": null, "ready": false,
                    "state": "creating", "is_default": false
                }
            ],
            "sink": {
                "key": "audio-endpoint-sink", "kind": "sink", "codec": "AAC", "ready": true,
                "state": "idle", "is_default": true
            },
            "source": {
                "key": "audio-endpoint-source", "kind": "source", "codec": null, "ready": true,
                "state": "suspended", "is_default": false
            }
        },
        {
            "device_key": "device-lantern", "active_profile_key": null, "profiles": [],
            "endpoints": [], "sink": null, "source": null
        }
    ]))
    .unwrap()
}

fn heard() -> SharedAudio {
    Ok(audio_devices())
}

fn unheard() -> SharedAudio {
    Err(ErrorCode::AudioUnavailable.error("connect to PipeWire: gone"))
}

async fn snapshots(kept: &mut Transcript) {
    let (daemon, _, _) = daemon(true);
    let full = Arc::new(every_field());
    let (before, stream) = (Some(EPOCH_BEFORE), stream::CHANGED);
    for (name, value) in [
        ("every field", SharedSnapshot::Available(Arc::clone(&full))),
        (
            "every reason",
            SharedSnapshot::Available(Arc::new(every_reason())),
        ),
    ] {
        daemon.snapshots.send_replace(state(value));
        let reply = call(&daemon, "bluetooth.snapshot", json!({})).await;
        kept.keep(&format!("reply bluetooth.snapshot {name}"), &reply);
    }
    let next = Published::marked(SharedSnapshot::Available(full), EPOCH, 1, before);
    daemon.snapshots.send_replace(next.clone());
    let reply = call(&daemon, "bluetooth.snapshot", json!({})).await;
    kept.keep("reply bluetooth.snapshot after an epoch", &reply);
    let changed = subscription::snapshot_event(next, "changed");
    kept.event("changed after an epoch", stream, changed);

    daemon
        .snapshots
        .send_replace(state(SharedSnapshot::Loading));
    let reply = call(&daemon, "bluetooth.snapshot", json!({})).await;
    kept.keep("error bluetooth.snapshot loading", &reply);
    let loading = subscription::snapshot_event(state(SharedSnapshot::Loading), "subscribed");
    kept.event("loading", stream, loading);
}

async fn sound(kept: &mut Transcript) {
    let (daemon, _, _) = daemon(true);
    for (name, value) in [
        ("reply bluetooth.audio.snapshot", heard()),
        (
            "error bluetooth.audio.snapshot loading",
            subscription::audio_loading(),
        ),
    ] {
        daemon.audio_snapshots.send_replace(state(value));
        let reply = call(&daemon, "bluetooth.audio.snapshot", json!({})).await;
        kept.keep(name, &reply);
    }
    for (name, value, phase) in [
        ("subscribed", heard(), "subscribed"),
        ("changed", heard(), "changed"),
        (
            "unavailable loading",
            subscription::audio_loading(),
            "subscribed",
        ),
    ] {
        let sent = subscription::audio_event(state(value), phase);
        kept.event(name, stream::AUDIO, sent);
    }

    let failed = || Some("persist: disk is full".to_string());
    let route = |configured, effective| {
        Some(DefaultRouteOutcome {
            configured,
            effective,
        })
    };
    for (name, seen, remember, error, route) in [
        ("setProfile", heard(), false, None, None),
        ("setProfile remembered", heard(), true, None, None),
        ("setProfile not remembered", heard(), true, failed(), None),
        ("setProfile unseen", unheard(), false, None, None),
        ("setProfile remembered, unseen", unheard(), true, None, None),
        (
            "setProfile not remembered, unseen",
            unheard(),
            true,
            failed(),
            None,
        ),
        ("setDefault", heard(), false, None, route(true, true)),
        (
            "setDefault unseen",
            unheard(),
            false,
            None,
            route(true, false),
        ),
    ] {
        let reply = answer(audio::applied(seen, remember, error, route).map(Into::into));
        let kind = if reply["ok"] == true {
            "reply"
        } else {
            "error"
        };
        kept.keep(&format!("{kind} bluetooth.audio.{name}"), &reply);
    }
    for (method, change) in [
        ("setProfile", audio::PROFILE),
        ("setDefault", audio::DEFAULT),
    ] {
        let (code, message) = change.unavailable;
        let refusal = refused(Refusal::new(code, message));
        kept.keep(
            &format!("error bluetooth.audio.{method} unavailable"),
            &refusal,
        );
    }
    let refusal = refused(Refusal::new(
        ErrorCode::AudioOperationFailed,
        "set the profile: refused",
    ));
    kept.keep("error bluetooth.audio.setProfile failed", &refusal);
}

fn gaps(kept: &mut Transcript) {
    for stream in [
        stream::PAIRING,
        stream::OPERATION,
        stream::SCAN,
        stream::OBEX,
    ] {
        let lagged = BroadcastEvent::<()>::Lagged(7);
        let gap = subscription::broadcast_event(lagged, |()| None).unwrap();
        kept.event("gap", stream, gap);
    }
}

async fn adapters(kept: &mut Transcript) {
    let patch = json!({"key": "adapter-study", "changes": {"alias": "Study"}});
    for (name, panics) in [
        ("reply bluetooth.adapter.update without a snapshot", false),
        ("error bluetooth.adapter.update without an outcome", true),
    ] {
        let mut effects = Effects::default();
        (effects.fail_snapshot, effects.panics) = (!panics, panics);
        let backend = Arc::new(TestBackend {
            complete: true,
            fail_scan_stop: false,
            scanning: Arc::default(),
            adapter: Some(Arc::new(effects)),
        });
        let mut reply = update(backend, patch.clone()).await;
        if let Some(message) = reply["error"]["message"].as_str() {
            // The runtime numbers its tasks; everything else is the daemon's.
            let (before, after) = message.split_once(": task ").unwrap();
            let (_, after) = after.split_once(' ').unwrap();
            reply["error"]["message"] = json!(format!("{before}: task 1 {after}"));
        }
        kept.keep(name, &reply);
    }
    let (daemon, _, _) = daemon(true);
    for (name, params) in [
        ("of every adapter", json!({"powered": true})),
        (
            "of every adapter, as null",
            json!({"adapter_key": null, "powered": true}),
        ),
    ] {
        let reply = call(&daemon, "bluetooth.setPowered", params).await;
        kept.keep(&format!("reply bluetooth.setPowered {name}"), &reply);
    }
}

async fn stages(kept: &mut Transcript) {
    let (daemon, mut events, _) = daemon(true);
    let params = json!({"key": "device-every-stage", "operation": "connect"});
    let receipt = call(&daemon, "bluetooth.device.operation", params).await;
    let id = receipt["data"]["operation"]["request_id"].as_str().unwrap();
    loop {
        let update = events.recv().await.unwrap().event;
        if update.event == "completed" {
            break;
        }
        let stage = update.stage.clone();
        let update = subscription::operation_event(update);
        kept.event_of(&stage, stream::OPERATION, update, (id, "operation-1"));
    }
}

async fn full(kept: &mut Transcript) {
    let (daemon, _events, _) = daemon(false);
    let mut refusal = Value::Null;
    for number in 0..65 {
        assert!(refusal.is_null());
        let params = json!({"key": format!("device-{number}"), "operation": "connect"});
        let reply = call(&daemon, "bluetooth.device.operation", params).await;
        if reply["ok"] != true {
            refusal = reply;
        }
    }
    kept.keep("error bluetooth.device.operation too many", &refusal);
    for (name, message) in [
        (
            "too many",
            shelllist_daemon_tokio::TaskAdmissionError::Full.to_string(),
        ),
        (
            "too late",
            shelllist_daemon_tokio::TaskAdmissionError::Closed.to_string(),
        ),
    ] {
        let refusal = Refusal::new(ErrorCode::SubscriptionUnavailable, message);
        kept.keep(&format!("error subscribe {name}"), &refused(refusal));
    }
    kept.keep("error subscribe nameless", &refused(nameless()));

    // Nobody can end an incoming transfer but a caller the daemon does not know.
    daemon.obex.incoming.pretend_active("obex-incoming-1").await;
    let reply = daemon.cancel_owned("obex-incoming-1", None).await;
    let reply = serde_json::from_str(&reply).unwrap();
    kept.keep("reply cancel incoming transfer", &reply);
}

async fn pairing(kept: &mut Transcript) {
    let (daemon, _, _) = daemon(false);
    let mut events = daemon.pairing.subscribe();
    let asked = daemon.pairing.pretend_asked();
    let key = daemon.pairing.device_key("hci0", bluer::Address::any());
    tokio::time::sleep(std::time::Duration::from_secs(61)).await;
    for name in ["requested", "cancelled too late"] {
        let update = subscription::pairing_event(events.recv().await.unwrap());
        kept.event_of(name, stream::PAIRING, update, (&key, "device-lantern"));
    }
    drop(asked);
}

#[tokio::test(start_paused = true)]
async fn messages_no_bluez_can_bring_about_keep_their_exact_text() {
    let mut kept = Transcript::default();
    snapshots(&mut kept).await;
    sound(&mut kept).await;
    gaps(&mut kept);
    adapters(&mut kept).await;
    stages(&mut kept).await;
    full(&mut kept).await;
    pairing(&mut kept).await;
    kept.check();
}
