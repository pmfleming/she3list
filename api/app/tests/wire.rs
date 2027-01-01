//! What is sent, byte for byte, and what a caller reads from it.
//!
//! These tests run with the feature `preserve_order` of `serde_json`, as a build beside
//! GPUI has it; see `Cargo.toml`. `daemons/app/src/frontend_contract.rs` compares the
//! same text without the feature.
use app_api::{
    API, Call, ClientMessage, ClientRequest, WireError,
    events::Event,
    fixtures::{self, FROZEN_TEXT},
    methods::{self, Method, Request},
    read_body, read_result,
    replies::{Cancelled, ErrorCode, Reply, Subscribed, error, success},
};
use serde_json::{Value, json};

/// Without this, the tests below would prove nothing about the order of the keys.
#[test]
fn the_hazard_is_switched_on() {
    let unsorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(unsorted, r#"{"b":1,"a":2}"#, "preserve_order is off");
}

fn frozen() -> impl Iterator<Item = (&'static str, &'static str)> {
    FROZEN_TEXT
        .lines()
        .map(|line| line.split_once('\t').unwrap())
}

#[test]
fn every_message_keeps_its_exact_text() {
    let ours = fixtures::messages();
    for ((name, message), (frozen_name, text)) in ours.iter().zip(frozen()) {
        assert_eq!(name, frozen_name);
        assert_eq!(message.to_string(), text, "{name}");
    }
    assert_eq!(ours.len(), frozen().count());
}

/// Reads a reply as its type and writes it again.
fn again(name: &str, text: &str) -> Result<Value, WireError> {
    macro_rules! method {
        ($method:ident) => {
            methods::$method::reply(read_result::<methods::$method>(API, text)?)
        };
    }
    let reply = match name.split_once(' ').unwrap().1 {
        "applications.catalog" | "catalog" => method!(Catalog),
        "applications.query" | "query" => method!(Query),
        "applications.refresh" => method!(Refresh),
        "applications.revision" => method!(Revision),
        "applications.history" | "history" => method!(History),
        "applications.energyOverview" | "energy" => method!(EnergyOverview),
        "applications.execute" | "execute" => method!(Execute),
        "applications.operation.status" | "status" => method!(OperationStatus),
        "applications.settings.update" | "settings" => method!(UpdateSettings),
        "applications.persistence" | "persistence" | "persistence-part" => method!(Persistence),
        "applications.persistence.choose" => method!(ChoosePersistence),
        "subscribe" => Reply::Subscribed(read_body::<Subscribed>(API, text)?),
        "cancel-subscription" | "cancel-operation" => {
            Reply::Cancelled(read_body::<Cancelled>(API, text)?)
        }
        other => panic!("no type for {other}"),
    };
    Ok(success(reply))
}

fn read_and_write(name: &str, text: &str) -> Result<Value, WireError> {
    if text.contains(r#""stream":"#) {
        return Ok(Event::parse(text)?.expect(name).into_value());
    }
    if !name.starts_with("error ") && name != "quoting" {
        return again(name, text);
    }
    let Err(WireError::Refused(refusal)) = read_body::<Value>(API, text) else {
        panic!("{name} is not a refusal");
    };
    let code = ErrorCode::parse(&refusal.code).expect(name);
    Ok(error(code, refusal.message))
}

#[test]
fn every_message_survives_its_type() -> Result<(), WireError> {
    for (name, text) in frozen() {
        assert_eq!(read_and_write(name, text)?.to_string(), text, "{name}");
    }
    // Every method and every stream is among them.
    for name in app_api::METHODS {
        assert!(
            frozen().any(|(it, _)| it == format!("reply {name}")),
            "{name}"
        );
    }
    Ok(())
}

/// Adds a field to every object, as a newer daemon may.
fn extend(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                // The keys of these are names of metrics.
                if key == "metrics" {
                    value.as_object_mut().unwrap().values_mut().for_each(extend);
                } else if key != "metric_availability" {
                    extend(value);
                }
            }
            map.insert("from_a_newer_daemon".into(), json!([{}]));
        }
        Value::Array(list) => list.iter_mut().for_each(extend),
        _ => {}
    }
}

#[test]
fn an_older_caller_reads_a_newer_daemon() -> Result<(), WireError> {
    for (name, text) in frozen() {
        let mut newer: Value = serde_json::from_str(text)?;
        extend(&mut newer);
        let newer = newer.to_string();
        assert_ne!(newer, text);
        if name == "event gap" {
            // The framework's own type is closed.
            assert!(Event::parse(&newer).is_err());
        } else {
            assert_eq!(read_and_write(name, &newer)?.to_string(), text, "{name}");
        }
    }
    let event = r#"{"protocol":"app-api","version":2,"stream":"applications.changed","event":"moved","subscription_id":"s","data":7}"#;
    assert_eq!(Event::parse(event)?, None);
    assert_eq!(ErrorCode::parse("request-too-large"), None);
    let other = event.replace(r#""version":2"#, r#""version":3"#);
    assert!(matches!(
        Event::parse(&other),
        Err(WireError::OtherApi { version: 3, .. })
    ));
    Ok(())
}

/// The table and the crate name the same socket.
#[test]
fn the_methods_are_tied_to_the_app_daemon() {
    assert_eq!(methods::SOCKETS, [app_api::SOCKET]);
    assert_eq!(app_api::SOCKET, "app-daemon");
}

/// What a caller writes is what the daemon reads.
#[test]
fn the_example_of_every_method_is_a_call() -> Result<(), WireError> {
    fn call<C: Call>(params: Value) -> Result<(), WireError>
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
        assert_eq!(serde_json::from_str::<Value>(sent.get())?, params);
        Request::decode(&method, params).expect("a call the daemon reads");
        Ok(())
    }
    for method in Method::ALL {
        let params = method.registry_entry()["params_example"].take();
        match method {
            Method::Catalog => call::<methods::Catalog>(params),
            Method::Query => call::<methods::Query>(params),
            Method::Refresh => call::<methods::Refresh>(params),
            Method::Revision => call::<methods::Revision>(params),
            Method::History => call::<methods::History>(params),
            Method::EnergyOverview => call::<methods::EnergyOverview>(params),
            Method::Execute => call::<methods::Execute>(params),
            Method::OperationStatus => call::<methods::OperationStatus>(params),
            Method::Persistence => call::<methods::Persistence>(params),
            Method::ChoosePersistence => call::<methods::ChoosePersistence>(params),
            Method::UpdateSettings => call::<methods::UpdateSettings>(params),
        }?;
    }
    Ok(())
}

#[test]
fn the_registry_is_the_frozen_one_and_sorted() -> serde_json::Result<()> {
    let frozen: Value = serde_json::from_str(include_str!("../test_support/app-api-v1.json"))?;
    let registry = app_api::registry();
    assert_eq!(registry, frozen["registry"]);
    let mut sorted = registry.clone();
    sorted.sort_all_objects();
    assert_eq!(registry.to_string(), sorted.to_string());
    Ok(())
}

/// There is one entry of a method, whoever asks for it.
#[test]
fn a_method_gives_the_entry_that_the_registry_has() {
    let registry = app_api::registry();
    let published = registry["methods"].as_array().unwrap();
    assert_eq!(published.len(), Method::ALL.len());
    for (method, published) in Method::ALL.iter().zip(published) {
        let entry = method.registry_entry().to_string();
        assert_eq!(entry, published.to_string(), "{}", method.name());
    }
}
