//! What is sent, byte for byte, and what a caller reads from it.
//!
//! These tests run with the feature `preserve_order` of `serde_json`, as a build beside
//! GPUI has it; see `Cargo.toml`. The daemon's own test,
//! `daemons/nm/src/daemon/socket/tests/wire_text.rs`, compares the same text without the
//! feature, as it comes off a socket.
use nm_api::{
    API, Call, ClientMessage, ClientRequest, WireError,
    events::Event,
    fixtures::{FROZEN_WORDS, frozen},
    methods::{self, Method, Request},
    model::{ConnectResult, WifiConnectTarget, WifiProfileSecret},
    params, read_body, read_result,
    refusal::{ErrorCode, refusal},
    registry::{self, STREAMS, Stream},
    replies::{Cancelled, QrImage, RequestStatus, Subscribed, success},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Without this, the tests below would prove nothing about the order of the keys.
#[test]
fn the_hazard_is_switched_on() {
    let unsorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(unsorted, r#"{"b":1,"a":2}"#, "preserve_order is off");
}

/// Calls a macro with the unit struct of every method.
macro_rules! for_method {
    ($method:expr, $call:ident) => {
        for_method!(@ $method, $call: WifiStatus WifiSetEnabled RadioSetWwanEnabled
            RadioSetAirplaneMode NetworkConnectivity NetworkPortalPrepare NetworkPortalClaim
            NetworkPortalComplete NetworkInventory NetworkDevices NetworkConnections
            NetworkState NetworkActivateProfile NetworkDeactivate NetworkStatisticsWatch
            HotspotCapabilities HotspotStatus HotspotStart HotspotStop VpnList VpnStatus
            VpnConnect VpnDisconnect WifiQrParse WifiQrRender WifiQrConnect WifiNetworks
            WifiBandStatus WifiBandSet WifiSaved WifiScan WifiConnectTarget WifiDisconnect
            WifiProfileOperation WifiSecretCapabilities WifiSecretProvide DiscoveryServices
            OperationStatus DaemonLogs)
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
    let words: Vec<&str> = name.split(' ').collect();
    let reply = match words[1] {
        "subscribe" => json!(read_body::<Subscribed>(API, text)?),
        "cancel" => json!(read_body::<Cancelled>(API, text)?),
        method => {
            let method = Method::parse(method).unwrap_or_else(|| panic!("no type for {name}"));
            for_method!(method, reply)
        }
    };
    Ok(success(reply))
}

fn read_and_write(name: &str, text: &str) -> Result<Value, WireError> {
    if name.starts_with("event ") {
        return Ok(Event::parse(text)?.expect(name).into_value());
    }
    if name.starts_with("record ") {
        // What `--json` of the command prints: without an envelope.
        let mut result = json!(serde_json::from_str::<ConnectResult>(text)?);
        result.sort_all_objects();
        return Ok(result);
    }
    match read_body::<Value>(API, text) {
        Err(WireError::Refused(error)) => {
            if ErrorCode::parse(&error.code).is_some() {
                return Ok(refusal(*error));
            }
            assert!(FOREIGN.contains(&error.code.as_str()), "{name}: {error:?}");
            Ok(shelllist_daemon_core::error(API, *error))
        }
        _ => again(name, text),
    }
}

/// Codes of the framework, for calls that never reach this daemon.
const FOREIGN: &[&str] = &["request-not-found", "request-too-large"];

/// Examples in the contract, written by hand before there were types. They can be read, and
/// only the text comes out another one: a `progress` without `candidate` and
/// `previous_reason`, which the daemon sends as null, and the `subscribed` events there,
/// which have the `subscription_id` in their data too.
fn is_short(name: &str) -> bool {
    name == "event wifi.connect progress fixture wifi-connect.stream"
        || name.contains(" subscribed fixture ")
}

fn messages() -> impl Iterator<Item = (&'static str, &'static str)> {
    frozen().filter(|(name, _)| !name.starts_with("registry "))
}

#[test]
fn every_message_survives_its_type() {
    for (name, text) in messages() {
        match read_and_write(name, text) {
            Ok(message) if is_short(name) => assert_ne!(message.to_string(), text, "{name}"),
            Ok(message) => assert_eq!(message.to_string(), text, "{name}"),
            Err(error) => panic!("{name}: {error}"),
        }
    }
}

#[test]
fn every_method_and_every_event_is_among_them() {
    let has = |name: &str| messages().any(|(it, _)| it.starts_with(name));
    for method in nm_api::METHODS {
        assert!(has(&format!("reply {method}")), "{method}");
    }
    for spec in STREAMS {
        for event in spec.events {
            let name = format!("event {} {event}", spec.stream);
            assert!(has(&name), "{name}");
        }
    }
}

/// Adds a field to every object, as a newer daemon may. Not where the keys are data, and a
/// reader keeps all of them.
fn extend(value: &mut Value) {
    const FREE: &[&str] = &["details", "event", "fields", "values"];
    match value {
        Value::Object(map) => {
            map.iter_mut()
                .filter(|(key, value)| !(value.is_object() && FREE.contains(&key.as_str())))
                .for_each(|(_, value)| extend(value));
            map.insert("from_a_newer_daemon".into(), json!([{}]));
        }
        Value::Array(list) => list.iter_mut().for_each(extend),
        _ => {}
    }
}

#[test]
fn an_older_caller_reads_a_newer_daemon() -> Result<(), WireError> {
    for (name, text) in messages() {
        if name.starts_with("refusal ") || is_short(name) {
            continue;
        }
        let mut newer: Value = serde_json::from_str(text)?;
        extend(&mut newer);
        let newer = newer.to_string();
        assert_ne!(newer, text);
        match read_and_write(name, &newer) {
            Ok(message) => assert_eq!(message.to_string(), text, "{name}"),
            Err(error) => panic!("{name}: {error}"),
        }
    }
    let event = r#"{"protocol":"nm-api","version":2,"stream":"wifi.scan","event":"paused","request_id":"scan-1","data":7}"#;
    assert_eq!(Event::parse(event)?, None);
    assert_eq!(Event::parse(&event.replace("wifi.scan", "wifi.new"))?, None);
    let other = event.replace(r#""version":2"#, r#""version":3"#);
    assert!(matches!(
        Event::parse(&other),
        Err(WireError::OtherApi { version: 3, .. })
    ));
    // Words that are new are read too, where a caller can go on without knowing them.
    assert_eq!(
        serde_json::from_str::<ErrorCode>(r#""newer""#)?,
        ErrorCode::Unknown
    );
    Ok(())
}

/// The other way round: `newest` came later than `daemon.logs` itself.
#[test]
fn a_page_of_the_log_is_read_without_its_newest_record() -> Result<(), WireError> {
    let older = r#"{"ok":true,"protocol":"nm-api","version":2,"data":{"logs":{"more":false,"records":[]}}}"#;
    let page = read_result::<methods::DaemonLogs>(API, older)?;
    assert_eq!((page.records.len(), page.newest), (0, 0));
    Ok(())
}

#[test]
fn the_last_event_of_a_connect_is_read_from_its_status() -> Result<(), WireError> {
    let text = |name| frozen().find(|(it, _)| *it == name).expect(name).1;
    let status =
        read_result::<methods::OperationStatus>(API, text("reply operation.status finished"))?;
    let RequestStatus::Finished {
        event,
        operation_revision,
        ..
    } = status
    else {
        panic!("{status:?}");
    };
    let event = Event::read(&event)?.expect("a connect");
    assert_eq!(event.operation_revision, Some(operation_revision));
    Ok(())
}

/// What a caller writes is what the daemon reads.
#[test]
fn the_example_of_every_method_is_a_call() -> Result<(), WireError> {
    fn call<C: Call>(typed: &C::Params) -> Result<(), WireError>
    where
        C::Params: serde::Serialize + serde::de::DeserializeOwned,
    {
        let line = serde_json::to_string(&ClientMessage::call::<C>("1", typed, None)?)?;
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
        assert_eq!(serde_json::from_str::<Value>(sent.get())?, json!(typed));
        Request::decode_text(&method, sent.get()).expect("a call the daemon reads");
        Ok(())
    }
    for method in Method::ALL {
        let text = registry::text(*method).params_example;
        Request::decode_text(method.name(), text).expect(text);
        macro_rules! example {
            ($method:ident) => {
                call::<methods::$method>(&serde_json::from_str(text)?)
            };
        }
        for_method!(method, example)?;
    }
    Ok(())
}

/// Empty parameters are those of a method that needs none.
#[test]
fn parameters_can_be_left_out_where_they_always_could() {
    for name in ["wifi.scan", "network.statistics.watch", "hotspot.start"] {
        assert!(Request::decode_text(name, "").is_ok(), "{name}");
    }
    for (name, text) in messages().filter(|(name, _)| name.ends_with(" empty text")) {
        let method = name.split(' ').nth(1).unwrap();
        let read = Request::decode_text(method, "");
        let refused = text.contains(r#""validation-error""#) && text.contains("line 1 column 0");
        assert_eq!(read.is_err(), refused, "{name}");
    }
}

/// The list of methods and streams in the code, and as the daemon has always told it.
#[test]
fn the_registry_is_the_frozen_one_and_sorted() {
    let registry = registry::contract_registry();
    for list in ["methods", "streams"] {
        let list = registry[list].as_array().unwrap();
        for entry in list {
            let mut sorted = entry.clone();
            sorted.sort_all_objects();
            assert_eq!(entry.to_string(), sorted.to_string());
        }
    }
    let entries = |prefix: &'static str, list: &str| {
        let list = registry[list].as_array().unwrap();
        let frozen: Vec<_> = frozen().filter(|(it, _)| it.starts_with(prefix)).collect();
        assert_eq!(frozen.len(), list.len());
        for ((name, text), entry) in frozen.into_iter().zip(list) {
            assert_eq!(entry.to_string(), text, "{name}");
        }
    };
    entries("registry method ", "methods");
    entries("registry stream ", "streams");
    let reference = registry::markdown_reference();
    let frozen: Vec<_> = frozen()
        .filter(|(it, _)| it.starts_with("registry reference "))
        .map(|(_, text)| text)
        .collect();
    let rows = reference.lines().filter(|it| it.starts_with("| `"));
    assert_eq!(rows.collect::<Vec<_>>(), frozen);
}

#[test]
fn every_stream_is_where_its_number_says() {
    for (stream, spec) in Stream::ALL.iter().zip(STREAMS) {
        assert_eq!(*stream, spec.stream);
    }
    assert_eq!(Stream::defaults().len(), 3);
    assert_eq!(Stream::parse_subscription("daemon.request"), None);
}

/// The words of a type can change without any frozen message that has them, as most states
/// of NetworkManager are in none.
#[test]
fn the_words_are_the_frozen_ones() -> Result<(), WireError> {
    let mut left: BTreeMap<_, _> = FROZEN_WORDS
        .lines()
        .filter_map(|line| line.strip_prefix("words ")?.split_once('\t'))
        .collect();
    macro_rules! words {
        ($($module:ident::$name:ident)*) => {$(
            let frozen = left.remove(stringify!($name)).expect(stringify!($name));
            let all = json!(nm_api::$module::$name::ALL).to_string();
            assert_eq!(all, frozen, stringify!($name));
        )*};
    }
    words!(events::Phase events::PromptRetired events::PersistenceOutcome params::ParameterKind params::LogLevel refusal::ErrorCode refusal::ErrorOperation refusal::ErrorSource registry::Stream registry::StreamDelivery replies::StartedStatus replies::CancelledKind replies::PortalChoice replies::WifiQrAuth replies::SecretAnswer replies::PersistenceStatus replies::DoneStatus model::NetworkManagerState model::DeviceState model::ActiveState model::VpnState model::ConnectivityState model::DeviceKind model::ConnectionKind model::WifiMode model::HealthSubject model::ConnectStatus model::AttemptStatus model::DisconnectStatus model::ActivateStatus model::DeactivateStatus model::VpnConnectStatus model::HotspotStartStatus model::HotspotStopStatus model::ShareStatus model::BandSelectionStatus);
    // Without a list of all, every word is read and written again, and the refusal of
    // another word has to name the same ones.
    macro_rules! enums {
        ($($module:ident::$name:ident)*) => {$(
            let frozen = left.remove(stringify!($name)).expect(stringify!($name));
            let all: Vec<nm_api::$module::$name> = serde_json::from_str(frozen)?;
            assert_eq!(json!(all).to_string(), frozen, stringify!($name));
            let refusal = serde_json::from_str::<nm_api::$module::$name>(r#""no word""#)
                .expect_err("no word")
                .to_string();
            let named: Vec<_> = refusal.split('`').skip(3).step_by(2).collect();
            assert_eq!(json!(named).to_string(), frozen, stringify!($name));
        )*};
    }
    enums!(params::AddressFamily params::PortalMode params::PortalOutcome model::AuthKind model::ConnectEnginePath model::ConnectFailureReason model::ConnectPhase replies::ForgetStatus model::HealthSeverity model::HealthTransitionKind model::HotspotSecurity model::HotspotUnavailableReason model::NetworkSnapshotSource model::PromptKind model::ReasonCategory model::SecurityClass model::WepKeyType model::WifiBand);
    assert!(left.is_empty(), "{left:?}");
    Ok(())
}

/// A type with nothing but words is in the frozen list, a new one too.
#[test]
fn no_type_of_words_is_left_out() {
    let mut types = Vec::new();
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut folders = vec![std::path::PathBuf::from(source)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            types.extend(types_of_words(&text));
        }
    }
    assert!(types.len() > 50, "only {} were found", types.len());
    for name in types {
        assert!(
            FROZEN_WORDS.contains(&format!("words {name}\t")),
            "{name} is not frozen"
        );
    }
}

/// The enums without data, and the types that the macro `words!` makes.
fn types_of_words(source: &str) -> Vec<String> {
    let name = |line: &str| line.split([' ', '{']).next().unwrap().to_owned();
    let blocks = |start: &str| {
        let ends = source.split(start).skip(1);
        ends.map(|rest| rest.split("\n}").next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let is_word = |line: &&str| {
        let word = line.trim().trim_end_matches(',');
        word.starts_with("//") || word.starts_with('#') || word.chars().all(char::is_alphanumeric)
    };
    let enums = blocks("\npub enum ");
    let enums = enums
        .iter()
        .filter(|it| it.lines().skip(1).all(|line| is_word(&line)));
    let made = blocks("\nwords! {\n");
    let made = made.iter().flat_map(|it| it.lines()).filter_map(|line| {
        let line = line.strip_prefix("    ")?;
        line.starts_with(char::is_uppercase).then_some(line)
    });
    enums.map(|it| name(it)).chain(made.map(name)).collect()
}

/// Passphrases, keys and pictures of them must not get into a log by way of `{:?}`.
#[test]
fn secrets_are_not_in_the_debug_text() -> Result<(), WireError> {
    // Every frozen message with a secret, read as its type. The passphrases are made up.
    const SECRETS: &[&str] = &["ex4mple7pa5s"];
    let mut seen = 0;
    for (name, text) in messages() {
        if !SECRETS.iter().any(|secret| text.contains(secret)) {
            continue;
        }
        seen += 1;
        let debug = if name.starts_with("event ") {
            format!("{:?}", Event::parse(text)?)
        } else {
            macro_rules! debug {
                ($method:ident) => {
                    format!("{:?}", read_result::<methods::$method>(API, text)?)
                };
            }
            let method = Method::parse(name.split(' ').nth(1).unwrap()).expect(name);
            for_method!(method, debug)
        };
        for secret in SECRETS {
            assert!(!debug.contains(secret), "{name}: {debug}");
        }
    }
    assert!(seen > 0);

    let secret = "hunter2";
    let auth = json!({"password": secret, "private_key_password": secret, "pin": secret});
    let update = json!({"password": secret, "secrets": {"psk": secret}});
    let path = "/org/freedesktop/NetworkManager/Settings/1";
    for (method, params) in [
        ("hotspot.start", json!({"passphrase": secret})),
        ("wifi.qr.parse", json!({"payload": secret})),
        ("wifi.qr.render", json!({"payload": secret})),
        ("wifi.qr.connect", json!({"payload": secret})),
        (
            "wifi.connectTarget",
            json!({"password": secret, "enterprise": auth}),
        ),
        (
            "wifi.secret.provide",
            json!({"request_id": "s", "password": secret, "values": {"psk": secret}}),
        ),
    ] {
        let request = Request::decode(method, params).expect(method);
        assert!(!format!("{request:?}").contains(secret));
    }
    let debugs = [
        format!(
            "{:?}",
            serde_json::from_value::<params::HotspotStartParams>(json!({"passphrase": secret}))?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<params::ConnectTargetParams>(
                json!({"target": {"ssid": "Example", "enterprise": auth}, "password": secret})
            )?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<WifiConnectTarget>(
                json!({"ssid": "Example", "enterprise": auth})
            )?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<params::ProfileOperationParams>(
                json!({"operation": "update", "path": path, "settings": update})
            )?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<params::SecretProvideParams>(
                json!({"request_id": "s", "password": secret, "values": {"psk": secret}})
            )?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<WifiProfileSecret>(json!({
            "path": path, "available": true, "kind": "psk", "secret_keys": ["psk"],
            "values": {"psk": secret}, "password": secret}))?
        ),
        format!(
            "{:?}",
            serde_json::from_value::<QrImage>(json!({
            "shareable": true, "ssid": "Example", "qr_payload": secret, "qr_svg": secret, "password": secret}))?
        ),
    ];
    for debug in debugs {
        assert!(!debug.contains(secret), "{debug}");
    }
    Ok(())
}
