//! What is sent, byte for byte, and what a caller reads from it.
//!
//! These tests run with the feature `preserve_order` of `serde_json`, as a build beside
//! GPUI has it; see `Cargo.toml`. The daemon's own test,
//! `daemons/clip/src/daemon/socket/tests/wire_text.rs`, compares the same text without
//! the feature, as it comes off a socket.
use clip_api::{
    API, Call, ClientMessage, ClientRequest, WireError,
    events::Event,
    fixtures::frozen,
    methods::{self, Method, Request},
    model::EntryKind,
    params::{EditCommitParams, PublishTextParams, QueryParams, SensitiveTextParams},
    read_body, read_result,
    replies::{Cancelled, ErrorCode, History, Reply, Subscribed, error, success},
};
use serde_json::{Value, json};

/// Without this, the tests below would prove nothing about the order of the keys.
#[test]
fn the_hazard_is_switched_on() {
    let unsorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(unsorted, r#"{"b":1,"a":2}"#, "preserve_order is off");
}

/// Calls a macro with the unit struct of every method.
macro_rules! for_method {
    ($method:expr, $call:ident) => {
        for_method!(@ $method, $call: SessionBegin SessionEnd SessionHidden SessionWait
            HistoryQuery HistorySearch HistoryRevision Details Thumbnail Action DeleteEntries EditBegin
            EditCommit EditCancel SetPaused Screenshot Interactive PublishText
            PublishSensitive PublishFiles GetSettings UpdateSettings WipePrepare WipeCommit
            OperationStatus)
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
        "subscribe" => Reply::Subscribed(read_body::<Subscribed>(API, text)?),
        "cancel-subscription" | "cancel-operation" => {
            Reply::Cancelled(read_body::<Cancelled>(API, text)?)
        }
        // The D-Bus method `Publish` answers like `publishText`.
        "clipboard.selection.publish" => reply!(PublishText),
        method => {
            let method = Method::ALL
                .iter()
                .find(|it| it.name() == method)
                .unwrap_or_else(|| panic!("no type for {name}"));
            for_method!(method, reply)
        }
    };
    Ok(success(reply))
}

/// `None` is a refusal by the framework, whose codes are not clip's.
fn read_and_write(name: &str, text: &str) -> Result<Option<Value>, WireError> {
    if name.starts_with("event ") {
        return Ok(Some(Event::parse(text)?.expect(name).into_value()));
    }
    if name.starts_with("reply ") {
        return again(name, text).map(Some);
    }
    let Err(WireError::Refused(refusal)) = read_body::<Value>(API, text) else {
        panic!("{name} is not a refusal");
    };
    Ok(ErrorCode::parse(&refusal.code).map(|code| error(code, refusal.message)))
}

#[test]
fn every_message_survives_its_type() -> Result<(), WireError> {
    let mut foreign = Vec::new();
    for (name, text) in frozen() {
        match read_and_write(name, text)? {
            Some(message) => assert_eq!(message.to_string(), text, "{name}"),
            None => foreign.push(name),
        }
    }
    assert_eq!(foreign, FOREIGN);
    // Every method, every stream and every kind of entry is among them.
    for name in clip_api::METHODS {
        let name = format!("reply {name}");
        assert!(frozen().any(|(it, _)| it.starts_with(&name)), "{name}");
    }
    for name in clip_api::STREAMS {
        let name = format!("event {name}");
        assert!(frozen().any(|(it, _)| it.starts_with(&name)), "{name}");
    }
    for kind in EntryKind::ALL {
        let kind = format!(r#""kind":{}"#, serde_json::to_string(&kind)?);
        assert!(frozen().any(|(_, text)| text.contains(&kind)), "{kind}");
    }
    Ok(())
}

/// A method name that is too long, and content without a type on D-Bus.
const FOREIGN: &[&str] = &[
    "error long-method",
    "error clipboard.selection.publish mime",
];

/// Adds a field to every object, as a newer daemon may.
fn extend(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.values_mut().for_each(extend);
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
        if name.starts_with("event ") && name.contains(" gap") {
            // The framework's own type is closed.
            assert!(Event::parse(&newer).is_err());
        } else if let Some(message) = read_and_write(name, &newer)? {
            assert_eq!(message.to_string(), text, "{name}");
        }
    }
    let event = r#"{"protocol":"clip-api","version":2,"stream":"clipboard.operation","event":"progress","subscription_id":"s","data":7}"#;
    assert_eq!(Event::parse(event)?, None);
    assert_eq!(ErrorCode::parse("of-a-newer-daemon"), None);
    let other = event.replace(r#""version":2"#, r#""version":3"#);
    assert!(matches!(
        Event::parse(&other),
        Err(WireError::OtherApi { version: 3, .. })
    ));
    Ok(())
}

/// The table and the crate name the same socket.
#[test]
fn the_methods_are_tied_to_the_clip_daemon() {
    assert_eq!(methods::SOCKETS, [clip_api::SOCKET]);
    assert_eq!(clip_api::SOCKET, "clip-daemon");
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
        macro_rules! example {
            ($method:ident) => {
                call::<methods::$method>(params)
            };
        }
        for_method!(method, example)?;
    }
    Ok(())
}

fn contract() -> Value {
    serde_json::from_str(include_str!("../test_support/clip-api-v1.json")).unwrap()
}

/// The list of methods in the code and the one in the contract file.
#[test]
fn the_registry_is_the_frozen_one_and_sorted() {
    let frozen = contract();
    let registry = clip_api::registry();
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
    assert_eq!(clip_api::METHODS, names("methods"));
    assert_eq!(clip_api::STREAMS, names("streams"));
}

/// There is one entry of a method, whoever asks for it.
#[test]
fn a_method_gives_the_entry_that_the_registry_has() {
    let registry = clip_api::registry();
    let published = registry["methods"].as_array().unwrap();
    assert_eq!(published.len(), Method::ALL.len());
    for (method, published) in Method::ALL.iter().zip(published) {
        let entry = method.registry_entry().to_string();
        assert_eq!(entry, published.to_string(), "{}", method.name());
    }
}

/// The example is older than `snapshot_revision`, which every daemon of this version has.
#[test]
fn the_page_of_the_contract_is_a_page() -> serde_json::Result<()> {
    let mut example = contract()["history_example"].take();
    example["snapshot_revision"] = json!(example["revision"].to_string());
    let page: History = serde_json::from_value(example.clone())?;
    assert_eq!(serde_json::to_value(page)?, example);
    Ok(())
}

/// Clipboard content must not get into a log by way of `{:?}`.
#[test]
fn content_is_not_in_the_debug_text() {
    let secret = "hunter2";
    let texts = [
        format!(
            "{:?}",
            QueryParams {
                query: secret.into(),
                ..QueryParams::default()
            }
        ),
        format!(
            "{:?}",
            Request::EditCommit(EditCommitParams {
                edit_id: "e".into(),
                value: secret.into(),
                paste_session_id: None,
            })
        ),
        format!(
            "{:?}",
            Request::PublishText(PublishTextParams {
                text: secret.into()
            })
        ),
        format!(
            "{:?}",
            Request::PublishSensitive(SensitiveTextParams {
                text: secret.into(),
                expiry_seconds: 30,
            })
        ),
    ];
    for text in texts {
        assert!(!text.contains(secret), "{text}");
    }
}
