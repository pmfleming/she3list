//! What is sent, byte for byte, and what a caller reads from it.
//!
//! These tests run with the feature `preserve_order` of `serde_json`, as a build beside
//! GPUI has it; see `Cargo.toml`. The daemon's own tests, `daemons/bt/tests/wire_text` and
//! `daemons/bt/src/daemon/tests/forced.rs`, compare the same text without the feature.
use bt_api::{
    API, Call, ClientMessage, ClientRequest, WireError,
    events::Event,
    fixtures::{CONTRACT, frozen},
    methods::{self, Method, Request},
    model::DisconnectReason,
    params::{DeviceOperation, PairingAnswer, ScanParams},
    read_body, read_result,
    replies::{
        Cancelled, ErrorCode, OutcomeState, Refusal, Reply, RequestKind, ScanReply, Subscribed,
        refused, success,
    },
    requests::{PairingEvent, pairing},
};
use serde_json::{Value, json};
use shelllist_daemon_core::CallError;

/// Without this, the tests below would prove nothing about the order of the keys.
#[test]
fn the_hazard_is_switched_on() {
    let unsorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(unsorted, r#"{"b":1,"a":2}"#, "preserve_order is off");
}

/// Calls a macro with the unit struct of every method.
macro_rules! for_method {
    ($method:expr, $call:ident) => {
        for_method!(@ $method, $call: Describe GetSnapshot Power Scan OperateAdapter UpdateAdapter
            UpdateManagement UpdateDevicePolicy GetObex SendFile AnswerFile GetAudio
            SetAudioProfile SetAudioDefault GetRequests OperationStatus OperateDevice
            AnswerPairing)
    };
    (@ $method:expr, $call:ident: $($name:ident)*) => {
        match $method { $(Method::$name => $call!($name),)* }
    };
}

/// Reads a reply as its type and writes it again.
fn again(name: &str, text: &str) -> Result<Value, WireError> {
    macro_rules! reply {
        ($method:ident) => {
            methods::$method::reply(read_result::<methods::$method>(API, text)?)
        };
    }
    let reply = match name.split(' ').nth(1).unwrap() {
        "subscribe" => Reply::from(read_body::<Subscribed>(API, text)?),
        "cancel" if name.ends_with(" scan") => read_body::<ScanReply>(API, text)?.into(),
        "cancel" => read_body::<Cancelled>(API, text)?.into(),
        method => {
            let method = Method::parse(method).unwrap_or_else(|| panic!("no type for {name}"));
            for_method!(method, reply)
        }
    };
    Ok(success(reply))
}

/// `None` is a refusal by the framework, whose codes are not the daemon's.
fn read_and_write(name: &str, text: &str) -> Result<Option<String>, WireError> {
    if name.starts_with("event ") {
        let event = Event::parse(text)?.expect(name);
        // Some were taken from D-Bus, because the socket does not give them.
        return Ok(Some(if text.starts_with(r#"{"protocol""#) {
            event.into_bus_text()
        } else {
            event.into_value().to_string()
        }));
    }
    if name.starts_with("reply ") {
        assert_eq!(Refusal::parse(text)?, None, "{name}");
        return Ok(Some(again(name, text)?.to_string()));
    }
    assert!(matches!(
        read_body::<Value>(API, text),
        Err(WireError::Refused(_))
    ));
    let refusal = Refusal::parse(text)?.expect(name);
    Ok(ErrorCode::parse(&refusal.error.code).map(|_| refused(refusal).to_string()))
}

#[test]
fn every_message_survives_its_type() -> Result<(), WireError> {
    let mut foreign = 0;
    for (name, text) in frozen() {
        match read_and_write(name, text)? {
            Some(message) => assert_eq!(message, text, "{name}"),
            None => foreign += 1,
        }
    }
    // A method without a name, and one whose name is too long.
    assert_eq!(foreign, 2);
    Ok(())
}

/// Every method, event, code and kind is in the frozen text, or it proves nothing of it.
#[test]
fn every_kind_of_message_is_frozen() {
    let has = |start: &str, part: &str| {
        frozen().any(|(name, text)| name.starts_with(start) && text.contains(part))
    };
    for name in bt_api::METHODS {
        assert!(has(&format!("reply {name}"), ""), "{name}");
    }
    for stream in bt_api::STREAMS {
        for event in bt_api::events::names(stream) {
            let start = format!("event {stream}");
            let socket = has(&start, &format!(r#""event":"{event}","protocol""#));
            let bus = has(&start, &format!(r#""event":"{event}","subscription_id""#));
            assert!(socket || bus, "{stream} {event}");
        }
    }
    for code in ErrorCode::ALL {
        // Only a caller that finds no daemon says it.
        let said = *code != ErrorCode::DaemonUnavailable;
        let text = format!(r#""code":"{}","message""#, code.as_str());
        assert_eq!(has("", &text), said, "{code:?}");
    }
    for operation in DeviceOperation::NAMES {
        let operation = format!(r#""operation":"{operation}""#);
        assert!(has("event bluetooth.operation", &operation), "{operation}");
    }
    let kinds = [
        pairing::PIN_CODE,
        pairing::PASSKEY,
        pairing::CONFIRMATION,
        pairing::AUTHORIZATION,
        pairing::SERVICE_AUTHORIZATION,
        pairing::DISPLAY_PIN,
        pairing::DISPLAY_PASSKEY,
    ];
    for kind in kinds {
        let kind = format!(r#""kind":"{kind}""#);
        assert!(has("event pairing.request", &kind), "{kind}");
    }
    let values = [
        json!([
            RequestKind::Subscription,
            RequestKind::Operation,
            RequestKind::ObexOutgoing,
            RequestKind::ObexTransfer
        ]),
        json!([
            OutcomeState::Applied,
            OutcomeState::Unknown,
            OutcomeState::NotAttempted
        ]),
        json!([
            DisconnectReason::Unknown,
            DisconnectReason::Timeout,
            DisconnectReason::Local,
            DisconnectReason::Remote,
            DisconnectReason::Authentication,
            DisconnectReason::Suspend
        ]),
    ];
    for (field, values) in ["kind", "state", "reason"].iter().zip(values) {
        for value in values.as_array().unwrap() {
            let text = format!(r#""{field}":{value}"#);
            assert!(has("reply", &text), "{text}");
        }
    }
}

/// Adds a field to every object, as a newer daemon may. Not to the reasons, whose keys are
/// names of operations and not fields.
fn extend(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let fields = map
                .iter_mut()
                .filter(|(name, _)| *name != "unsupported_reasons");
            fields.for_each(|(_, value)| extend(value));
            map.insert("from_a_newer_daemon".into(), json!([{}]));
        }
        Value::Array(list) => list.iter_mut().for_each(extend),
        _ => {}
    }
}

#[test]
fn an_older_caller_reads_a_newer_daemon() -> Result<(), WireError> {
    for (name, text) in frozen() {
        // The registry is not a type.
        if name == "reply bluetooth.protocol.describe" {
            continue;
        }
        let mut newer: Value = serde_json::from_str(text)?;
        extend(&mut newer);
        let newer = newer.to_string();
        assert_ne!(newer, text);
        if name.starts_with("event ") && name.ends_with(" gap") {
            // The framework's own type is closed.
            assert!(Event::parse(&newer).is_err());
        } else if let Some(message) = read_and_write(name, &newer)? {
            assert_eq!(message, text, "{name}");
        }
    }
    let event = r#"{"protocol":"bt-api","version":2,"stream":"bluetooth.operation","event":"paused","subscription_id":"s","data":7}"#;
    assert_eq!(Event::parse(event)?, None);
    let stream = event.replace("bluetooth.operation", "bluetooth.weather");
    assert_eq!(Event::parse(&stream)?, None);
    assert_eq!(ErrorCode::parse("of-a-newer-daemon"), None);
    let other = event.replace(r#""version":2"#, r#""version":3"#);
    assert!(matches!(
        Event::parse(&other),
        Err(WireError::OtherApi { version: 3, .. })
    ));
    let other =
        r#"{"protocol":"clip-api","version":2,"ok":false,"error":{"code":"a","message":""}}"#;
    assert!(matches!(
        Refusal::parse(other),
        Err(WireError::OtherApi { version: 2, .. })
    ));
    Ok(())
}

/// What a caller writes is what the daemon reads.
fn call<C: Call>(params: &Value) -> Result<Request, WireError>
where
    C::Params: serde::Serialize + serde::de::DeserializeOwned,
{
    let typed: C::Params = serde_json::from_value(params.clone())?;
    let line = serde_json::to_string(&ClientMessage::call::<C>("1", &typed, None)?)?;
    let read: ClientMessage = serde_json::from_str(&line)?;
    let ClientRequest::Call {
        method,
        params: sent,
        ..
    } = read.request
    else {
        panic!("{line}");
    };
    assert_eq!(method, C::NAME);
    assert_eq!(&serde_json::from_str::<Value>(sent.get())?, params);
    Ok(Request::decode(&method, params.clone()).expect("a call the daemon reads"))
}

#[test]
fn the_example_of_every_method_is_a_call() -> Result<(), WireError> {
    for method in Method::ALL {
        let params = method.registry_entry()["params_example"].take();
        macro_rules! example {
            ($method:ident) => {
                call::<methods::$method>(&params)
            };
        }
        for_method!(method, example)?;
    }
    Ok(())
}

#[test]
fn every_operation_is_a_call() -> Result<(), WireError> {
    use methods::{OperateAdapter, OperateDevice, Scan};
    for params in [
        json!({"operation": "set-alias", "alias": "Study"}),
        json!({"operation": "set-discoverable", "discoverable": true}),
        json!({"operation": "set-pairable", "pairable": false}),
        json!({"operation": "set-discoverable-timeout", "timeout": 0}),
        json!({"operation": "set-pairable-timeout", "timeout": u32::MAX}),
    ] {
        call::<OperateAdapter>(&keyed(params))?;
    }
    for params in [
        json!({"operation": "pair", "power_on": true, "trust_after_pair": false,
            "fast_pair_anti_spoofing_public_key": "key"}),
        json!({"operation": "connect", "power_on": null, "trust": null, "wait_for_services": null}),
        json!({"operation": "disconnect"}),
        json!({"operation": "remove"}),
        json!({"operation": "set-trusted", "trusted": true}),
        json!({"operation": "set-blocked", "blocked": true}),
        json!({"operation": "set-wake-allowed", "wake_allowed": true}),
        json!({"operation": "set-alias", "alias": "Lantern"}),
        json!({"operation": "reset-alias"}),
        json!({"operation": "provision-fast-pair", "anti_spoofing_public_key": null}),
        json!({"operation": "set-multipoint", "enabled": true}),
        json!({"operation": "set-noise-control", "mode": "off"}),
    ] {
        call::<OperateDevice>(&keyed(params))?;
    }
    call::<Scan>(&json!({"enabled": false, "request_id": null}))?;
    call::<Scan>(&json!({"adapter_key": null, "enabled": true, "timeout_ms": 1}))?;
    Ok(())
}

fn keyed(mut params: Value) -> Value {
    params["key"] = "opaque".into();
    params
}

fn refusal(method: &str, params: Value) -> String {
    match Request::decode(method, params) {
        Err(CallError::Params(error)) => error.to_string(),
        other => panic!("{method}: {other:?}"),
    }
}

/// The daemon's words. `daemons/bt/tests/wire_text` has them all; these are the places where
/// reading them as types could have changed them.
#[test]
fn wrong_parameters_are_refused_in_the_words_of_the_daemon() {
    for params in [
        json!(null),
        json!([]),
        json!("text"),
        json!({}),
        json!({"key": ""}),
    ] {
        assert_eq!(
            refusal("bluetooth.device.operation", params),
            "missing or invalid string parameter 'key'"
        );
    }
    // Of two wrong ones, the one that was always named.
    for (method, params, words) in [
        (
            "bluetooth.setPowered",
            json!({"powered": 1, "adapter_key": 1}),
            "invalid optional string parameter 'adapter_key'",
        ),
        (
            "bluetooth.audio.setProfile",
            json!({"remember": null}),
            "remember must be a boolean on setProfile",
        ),
        (
            "bluetooth.audio.setDefault",
            json!({"remember": true}),
            "remember must be a boolean on setProfile",
        ),
        (
            "bluetooth.adapter.update",
            json!({"key": "a", "changes": {"pairable_timeout": -1, "discoverable_timeout": 0.5}}),
            "missing or invalid unsigned integer parameter 'discoverable_timeout'",
        ),
    ] {
        assert_eq!(refusal(method, params), words);
    }
    // `serde_json` looks for a place at the end of a message.
    for name in [
        "x at line 0 column 0",
        "x at line 07 column 1",
        "x at line 1 column 2",
        "\n",
    ] {
        assert_eq!(
            refusal(
                "bluetooth.device.operation",
                json!({"key": "a", "operation": name})
            ),
            format!("unsupported Bluetooth device operation: {name}")
        );
    }
}

/// These parameters are wrong, but the daemon has something else to say first.
#[test]
fn some_parameters_are_refused_only_when_the_daemon_looks_at_them() {
    let Ok(Request::OperateDevice(params)) = Request::decode(
        "bluetooth.device.operation",
        json!({"key": "a", "operation": "pair", "power_on": 1, "wait_for_services": "ignored"}),
    ) else {
        panic!("an operation");
    };
    let DeviceOperation::Pair {
        power_on,
        trust_after_pair,
        ..
    } = params.operation
    else {
        panic!("a pairing");
    };
    assert_eq!(
        power_on.get(),
        Err("invalid optional boolean parameter 'power_on'")
    );
    assert_eq!(trust_after_pair.get(), Ok(&None));

    let management = |params| match Request::decode("bluetooth.management.update", params) {
        Ok(Request::UpdateManagement(change)) => change,
        other => panic!("{other:?}"),
    };
    let change = management(json!([]));
    assert_eq!(change.get(), Err("management update must be an object"));
    // Sorted by name, in whatever order they came.
    let change = management(json!({"trust_after_pair": 1, "launch_state": 1}));
    assert_eq!(change.get(), Err("launch_state must be a string"));

    let Ok(Request::UpdateDevicePolicy(update)) = Request::decode(
        "bluetooth.device.policy.update",
        json!({"key": "a", "wait_for_services": null, "audio_route_on_connect": "switch"}),
    ) else {
        panic!("a policy");
    };
    let changes = update.changes.get().unwrap();
    assert_eq!(changes.wait_for_services, Some(None));
    assert_eq!(changes.trust_after_pair, None);
}

#[test]
fn a_scan_starts_when_nothing_is_said() {
    let scan = |params| match Request::decode("bluetooth.scan", params) {
        Ok(Request::Scan(scan)) => scan,
        other => panic!("{other:?}"),
    };
    let start = ScanParams::Start {
        adapter_key: None,
        timeout_ms: 15_000,
    };
    assert_eq!(scan(json!([])), start);
    // What a search does not need is not looked at.
    assert_eq!(scan(json!({"request_id": 1})), start);
    let stop = ScanParams::Stop { request_id: None };
    assert_eq!(scan(json!({"enabled": false, "timeout_ms": "x"})), stop);
}

/// The list of methods in the code and the one in the contract file.
#[test]
fn the_registry_is_the_frozen_one_and_sorted() {
    let frozen: Value = serde_json::from_str(CONTRACT).unwrap();
    let registry = bt_api::registry();
    assert_eq!(registry, frozen["registry"]);
    let mut sorted = registry.clone();
    sorted.sort_all_objects();
    assert_eq!(registry.to_string(), sorted.to_string());

    let names = |list: &str| -> Vec<String> {
        let list = frozen["registry"][list].as_array().unwrap();
        list.iter()
            .map(|it| it["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(bt_api::METHODS, names("methods"));
    assert_eq!(bt_api::STREAMS, names("streams"));
}

/// The contract file has examples of its own, with the epochs and times of nobody.
#[test]
fn the_examples_of_the_contract_are_messages() -> Result<(), WireError> {
    let contract: Value = serde_json::from_str(CONTRACT)?;
    let mut messages = vec![
        ("reply bluetooth.snapshot", contract["snapshot"].clone()),
        (
            "reply bluetooth.audio.snapshot",
            contract["audio_snapshot"].clone(),
        ),
        (
            "reply bluetooth.obex.snapshot",
            contract["obex_snapshot"].clone(),
        ),
        (
            "reply bluetooth.adapter.update",
            contract["adapter_update"].clone(),
        ),
        (
            "reply bluetooth.operation.status",
            contract["operation_ordering"]["status"].clone(),
        ),
    ];
    for name in [
        "obex_authorization_event",
        "obex_event",
        "operation_event",
        "pairing_event",
        "scan_event",
    ] {
        messages.push(("event", contract[name].clone()));
    }
    for (name, message) in contract["snapshot_ordering"].as_object().unwrap() {
        messages.push(match name.as_str() {
            "audio_read" => ("reply bluetooth.audio.snapshot", message.clone()),
            _ if !name.ends_with("_read") => ("event", message.clone()),
            _ if message["ok"] == true => ("reply bluetooth.snapshot", message.clone()),
            _ => ("error", message.clone()),
        });
    }
    for (name, message) in messages {
        let text = message.to_string();
        let again = read_and_write(&format!("{name} "), &text)?;
        assert_eq!(again, Some(text));
    }
    Ok(())
}

/// A PIN must not get into a log by way of `{:?}`.
#[test]
fn a_pin_is_not_in_the_debug_text() {
    let answer = PairingAnswer {
        request_id: "pairing-1".into(),
        accept: true,
        value: Some("004711".into()),
    };
    let prompt = PairingEvent {
        event: "display".into(),
        request_id: "pairing-1".into(),
        kind: pairing::DISPLAY_PASSKEY.into(),
        device_key: "device-1".into(),
        response_required: false,
        value: Some("004711".into()),
        entered: None,
        service: None,
        reason: None,
        timeout_ms: 0,
    };
    for text in [format!("{answer:?}"), format!("{prompt:?}")] {
        assert!(text.contains("pairing-1"), "{text}");
        assert!(!text.contains("4711"), "{text}");
    }
    // A request names its method and nothing else.
    let request = Request::AnswerPairing(answer);
    assert_eq!(format!("{request:?}"), "AnswerPairing(..)");
}
