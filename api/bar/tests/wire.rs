//! What is sent, byte for byte, and what a caller reads from it.
//!
//! These tests run with the feature `preserve_order` of `serde_json`, as a build beside
//! GPUI has it; see `Cargo.toml`. In `bar-daemon-core`,
//! `src/daemon/subscriptions/wire_text.rs` compares the same text without the feature.
use std::{any::TypeId, path::Path, sync::LazyLock};

use bar_api::{
    API, Call, CallError, ClientMessage, ClientRequest, Component, NoParams, Publication,
    ServerMessage, Snapshot, State, WireError, activity, check_params, displays,
    events::{self, Event},
    fixtures::FROZEN_TEXT,
    method_entry, method_example, method_sockets, methods, notifications,
    power::{battery, operations, profile, sleep},
    publication::project,
    read_body, read_result,
    replies::{Cancelled, ErrorCode, Subscribed, attach_snapshot, error, read_snapshot, success},
    snapshot, status, stream,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// Without this, the tests below would prove nothing about the order of the keys.
#[test]
fn the_hazard_is_switched_on() {
    let unsorted = json!({"b": 1, "a": 2}).to_string();
    assert_eq!(unsorted, r#"{"b":1,"a":2}"#, "preserve_order is off");
}

/// The daemons make their states with these, and an event sends such a state as it is.
#[test]
fn a_state_is_sent_with_sorted_keys() {
    #[derive(Serialize)]
    struct Theme {
        seed: Seed,
        dark: bool,
    }
    #[derive(Serialize)]
    struct Seed {
        name: &'static str,
        colour: &'static str,
    }
    let theme = Theme {
        seed: Seed {
            name: "sea",
            colour: "#008577",
        },
        dark: true,
    };
    let publication = Publication {
        epoch: "e".into(),
        revision: 2,
        previous_epoch: Some("d".into()),
    };
    let sent = project(&theme, Some(&publication)).to_string();
    let publication = r#""_publication":{"epoch":"e","previous_epoch":"d","revision":2}"#;
    let state = r##""dark":true,"seed":{"colour":"#008577","name":"sea"}"##;
    assert_eq!(sent, format!("{{{publication},{state}}}"));
    let without = project(&theme, None).to_string();
    assert_eq!(without, format!("{{{state}}}"));
}

#[test]
fn a_state_beside_a_reply_is_sent_with_sorted_keys() {
    let mut reply = success(json!({"theme": "a", "media": "b"}));
    attach_snapshot(&mut reply, |stream| json!({"name": stream.name, "a": 1}));
    assert_eq!(
        reply["data"].to_string(),
        r#"{"media":"b","snapshot":{"media":{"a":1,"name":"media.changed"},"theme":{"a":1,"name":"theme.changed"}},"theme":"a"}"#
    );
}

struct Message {
    /// Such as `reply`.
    kind: &'static str,
    /// The method, stream or record.
    of: &'static str,
    name: &'static str,
    text: &'static str,
}

fn frozen() -> impl Iterator<Item = Message> {
    static LINES: LazyLock<Vec<String>> = LazyLock::new(|| {
        let mut lines: Vec<String> = FROZEN_TEXT.lines().map(str::to_owned).collect();
        // The clocks in the state beside these two replies follow the time, so an empty
        // state was put in its place, and that one has no publication. The state beside
        // `media.operation` has one.
        for name in [
            "reply locations.add socket.done\t",
            "reply locations.remove socket.done\t",
        ] {
            let line = lines.iter_mut().find(|line| line.starts_with(name));
            let line = line.expect(name);
            let mut reply: Value = serde_json::from_str(&line[name.len()..]).unwrap();
            assert!(reply["data"]["snapshot"]["activity"]["_publication"].is_null());
            reply["data"].as_object_mut().unwrap().remove("snapshot");
            reply.sort_all_objects();
            *line = format!("{name}{reply}");
        }
        lines
    });
    LINES.iter().map(|line| {
        let (name, text) = line.split_once('\t').unwrap();
        let (kind, rest) = name.split_once(' ').unwrap();
        let of = rest.split(' ').next().unwrap();
        Message {
            kind,
            of,
            name,
            text,
        }
    })
}

/// Reads parameters, and writes them as a caller does.
fn call<C: Call>(params: &str) -> Result<Value, WireError>
where
    C::Params: Serialize + DeserializeOwned,
{
    let params: C::Params = serde_json::from_str(params)?;
    let line = serde_json::to_string(&ClientMessage::call::<C>("1", &params, None)?)?;
    let read: ClientMessage = serde_json::from_str(&line)?;
    let ClientRequest::Call { method, params, .. } = read.request else {
        panic!("{line}");
    };
    assert_eq!(method, C::NAME);
    Ok(serde_json::from_str(params.get())?)
}

/// What the tests do with a method, whatever its types are.
struct Method {
    name: &'static str,
    /// Such a method ignores what it is sent.
    takes_nothing: fn() -> bool,
    call: fn(&str) -> Result<Value, WireError>,
    /// Reads a reply as its type and writes it again.
    reply: fn(&str) -> Result<Value, WireError>,
}

macro_rules! typed {
    ($($module:ident :: $method:ident),+ $(,)?) => {
        const TYPED: &[Method] = &[$(Method {
            name: $module::$method::NAME,
            takes_nothing: || {
                TypeId::of::<<$module::$method as Call>::Params>() == TypeId::of::<NoParams>()
            },
            call: call::<$module::$method>,
            reply: |text| {
                read_result::<$module::$method>(API, text)
                    .map(|result| success($module::$method::reply(result)))
            },
        }),+];
    };
}

typed!(
    snapshot::ReadSnapshot,
    status::MediaOperation,
    status::ConfigureTheme,
    status::ResolveTheme,
    status::AdjustAudio,
    status::SetAudioMuted,
    status::SetInputMuted,
    status::AdjustBrightness,
    status::SetBrightness,
    activity::Refresh,
    activity::SearchLocations,
    activity::AddLocation,
    activity::RemoveLocation,
    activity::LocationStatus,
    activity::SetManualLocation,
    activity::ReturnToAutomaticLocation,
    activity::DetectLocation,
    activity::ResumeLocation,
    activity::QueryRange,
    activity::CreateTodo,
    activity::CompleteTodo,
    activity::DeleteTodo,
    activity::ListAgenda,
    activity::GetItem,
    activity::CreateItem,
    activity::PatchItem,
    activity::DeleteItem,
    activity::MarkDays,
    activity::ReadReceipt,
    activity::ReadSchedule,
    displays::EditProfiles,
    displays::SetPolicy,
    displays::SetFocus,
    displays::ResetFocus,
    displays::PreviewLayout,
    displays::ConfirmLayout,
    displays::RevertLayout,
    notifications::TogglePanel,
    notifications::ToggleDnd,
    notifications::SetDnd,
    notifications::SetAppPolicy,
    notifications::PrepareDelete,
    notifications::Delete,
    notifications::List,
    notifications::QueryCenter,
    notifications::QueryHistory,
    notifications::Dismiss,
    notifications::SnoozeSharing,
    notifications::ContextAction,
    notifications::SetSettings,
    notifications::SetReading,
    notifications::Clear,
    notifications::ClearGroup,
    notifications::Snooze,
    notifications::InvokeAction,
    notifications::SendReply,
    battery::BatteryHistory,
    battery::SetThresholds,
    battery::SetProtection,
    battery::ChargeOnce,
    battery::SetChargingInhibited,
    battery::StartCalibration,
    battery::CancelCalibration,
    battery::SetAlertPolicy,
    operations::Start,
    operations::Status,
    operations::Cancel,
    profile::SetProfile,
    profile::ResumeAutomatic,
    profile::SetBatteryAware,
    profile::SetActionEnabled,
    sleep::Lock,
    sleep::Suspend,
    sleep::Hibernate,
    sleep::SetKeepAwake,
    sleep::SetPolicy,
    sleep::Idle,
    sleep::CancelCritical,
    sleep::SetCriticalPolicy,
);

fn typed(name: &str) -> Option<&'static Method> {
    TYPED.iter().find(|method| method.name == name)
}

/// What has no type yet. The plan in `README.md` says when it gets one.
const LATER_METHODS: &[&str] = &["search.", "updates.", "workspace."];
const LATER_STREAMS: &[&str] = &[
    stream::WORKSPACES,
    stream::WORKAREA,
    stream::COMPOSITOR,
    stream::UPDATES,
];

#[test]
fn everything_is_typed_or_planned() {
    assert!(TYPED.iter().map(|it| it.name).eq(methods()));
    // Each method in the contract has a type or is of a family that is still to move. So a
    // family that moved has to leave `LATER_METHODS`.
    for it in frozen().filter(|it| it.kind == "registry" && it.of == "method") {
        let name = it.name.rsplit(' ').next().unwrap();
        let later = LATER_METHODS.iter().any(|family| name.starts_with(family));
        assert_ne!(methods().any(|it| it == name), later, "{name}");
    }
    for name in bar_api::STREAMS {
        assert_ne!(
            State::STREAMS.contains(name),
            LATER_STREAMS.contains(name),
            "{name}"
        );
    }
    for method in TYPED {
        let has = |kind| frozen().any(|it| it.kind == kind && it.of == method.name);
        assert!(has("request") && has("reply"), "{}", method.name);
    }
    for stream in State::STREAMS {
        for event in ["subscribed", "changed"] {
            let event = format!(r#""event":"{event}""#);
            assert!(
                frozen()
                    .any(|it| it.kind == "event" && it.of == *stream && it.text.contains(&event)),
                "{stream} {event}"
            );
        }
    }
}

/// `modules!` is written by hand, and what it does not name is missing in [`methods`] too.
#[test]
fn every_file_with_a_table_is_in_the_list_of_modules() {
    fn tables(folder: &Path, module: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = match path.file_stem().unwrap().to_str().unwrap() {
                "mod" => module.to_owned(),
                name if module.is_empty() => name.to_owned(),
                name => format!("{module}::{name}"),
            };
            if path.is_dir() {
                tables(&path, &name, found);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let mut code = text.lines().filter(|it| !it.trim_start().starts_with("//"));
            if code.any(|it| it.contains("declare_api! {")) {
                found.push(name);
            }
        }
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    tables(&source, "", &mut found);
    found.sort();

    let text = std::fs::read_to_string(source.join("lib.rs")).unwrap();
    let (_, list) = text.split_once("\nmodules!(").unwrap();
    let (list, _) = list.split_once(");").unwrap();
    let mut listed: Vec<&str> = list.split(',').map(str::trim).collect();
    listed.sort();
    assert_eq!(found, listed);
}

#[test]
fn the_contract_keeps_its_exact_text() {
    for it in frozen().filter(|it| it.kind == "registry") {
        let name = it.name.rsplit(' ').next().unwrap();
        let entry = match it.of {
            "method" => method_entry(name),
            _ => Some(events::registry(stream::find(name).unwrap())),
        };
        if let Some(entry) = entry {
            assert_eq!(entry.to_string(), it.text, "{name}");
        }
    }
}

/// Whether the daemon refused a request of this method for this reason.
fn refused(method: &str, reason: &str) -> bool {
    let mut refusals = frozen().filter(|it| it.kind == "refusal" && it.of == method);
    refusals.any(|it| match read_body::<Value>(API, it.text) {
        Err(WireError::Refused(refusal)) => refusal.message.ends_with(reason),
        _ => panic!("{} is not a refusal", it.name),
    })
}

/// Whether nothing of `part` was lost. What was left out may be written out.
fn contains(whole: &Value, part: &Value) -> bool {
    match (whole, part) {
        (Value::Object(whole), Value::Object(part)) => part
            .iter()
            .all(|(key, part)| whole.get(key).is_some_and(|whole| contains(whole, part))),
        _ => whole == part,
    }
}

#[test]
fn every_request_is_read_and_written() {
    for it in frozen().filter(|it| it.kind == "request") {
        let Some(method) = typed(it.of) else { continue };
        let written = match (method.call)(it.text) {
            Ok(written) => written,
            Err(WireError::Json(error)) => {
                let error = error.to_string();
                let error = error.split(" at line ").next().unwrap();
                assert!(refused(it.of, error), "{}: {error}", it.name);
                continue;
            }
            Err(error) => panic!("{}: {error}", it.name),
        };
        let again = (method.call)(&written.to_string()).unwrap();
        assert_eq!(again, written, "{}", it.name);
        if it.of == displays::PreviewLayout::NAME {
            // From a form, see `a_form_may_send_what_it_has`.
            continue;
        }
        if (method.takes_nothing)() {
            assert_eq!(written, json!({}), "{}", it.name);
            continue;
        }
        let request: Value = serde_json::from_str(it.text).unwrap();
        if request.is_null() {
            // `bar.snapshot` also takes this for no parameters.
            assert_eq!(written, json!({}), "{}", it.name);
            continue;
        }
        assert!(contains(&written, &request), "{}: {written}", it.name);
    }
}

/// `None` for what has no type yet.
fn read_and_write(it: &Message, text: &str) -> Result<Option<Value>, WireError> {
    let written = match (it.kind, it.of) {
        ("event", _) => return Ok(Event::parse(text)?.map(Event::into_value)),
        ("reply", "subscribe") => success(read_body::<Subscribed>(API, text)?),
        ("reply", "cancel") => success(read_body::<Cancelled>(API, text)?),
        ("reply", "bar.snapshot") => (typed(it.of).unwrap().reply)(text)?,
        ("reply", method) => {
            let Some(method) = typed(method) else {
                return Ok(None);
            };
            let mut reply = (method.reply)(text)?;
            if let Some(snapshot) = read_snapshot(text)? {
                reply["data"]["snapshot"] = json!(snapshot);
                reply.sort_all_objects();
            }
            reply
        }
        ("refusal", _) => {
            let Err(WireError::Refused(refusal)) = read_body::<Value>(API, text) else {
                panic!("{} is not a refusal", it.name);
            };
            let Some(code) = ErrorCode::parse(&refusal.code) else {
                assert!(typed(it.of).is_none(), "{}", it.name);
                return Ok(None);
            };
            if refusal.retryable.is_some() {
                // The framework around the daemon refused.
                return Ok(None);
            }
            error(code, refusal.message)
        }
        _ => return Ok(None),
    };
    Ok(Some(written))
}

#[test]
fn every_message_survives_its_type() -> Result<(), WireError> {
    for it in frozen() {
        if let Some(written) = read_and_write(&it, it.text)? {
            assert_eq!(written.to_string(), it.text, "{}", it.name);
        } else if it.kind == "event" {
            assert!(LATER_STREAMS.contains(&it.of), "{}", it.name);
        }
    }
    Ok(())
}

#[test]
fn the_lines_of_the_socket_have_messages_inside() -> Result<(), WireError> {
    for it in frozen().filter(|it| it.kind == "record") {
        match ServerMessage::parse(it.text)? {
            ServerMessage::Response { result, .. } => {
                read_body::<Subscribed>(API, result.expect(it.name).get())?;
            }
            ServerMessage::Event { stream, event, .. } => {
                let event = Event::parse(event.get())?.expect(it.name);
                assert_eq!(event.stream, stream);
            }
            other => panic!("{}: {other:?}", it.name),
        }
    }
    Ok(())
}

const NEWER: &str = "from_a_newer_daemon";
/// The keys in these are data.
const MAPS: &[&str] = &[
    "metadata_sources",
    "days",
    "app_policies",
    "values",
    "saved",
    "profile_bindings",
];
/// These are closed, see `activity::location::Place`, `activity::agenda`,
/// `displays::layout` and `notifications::settings`.
const CLOSED: &[&str] = &[
    "place",
    "effective_place",
    "places",
    "schedule",
    "policy",
    "capabilities",
    "item",
    "settings",
    "layout",
    "configured_outputs",
    "advanced_observed",
];

/// Adds a field to every object, as a newer daemon may.
fn extend(value: &mut Value) {
    match value {
        // Every field of a theme is a colour, so it can get only colours.
        Value::Object(map) if map.contains_key("onPrimary") => {}
        Value::Object(map) => {
            let known = map.iter_mut().filter(|(key, _)| {
                let key = key.as_str();
                !MAPS.contains(&key) && !CLOSED.contains(&key)
            });
            known.for_each(|(_, value)| extend(value));
            map.insert(NEWER.into(), json!([{}]));
        }
        Value::Array(list) => list.iter_mut().for_each(extend),
        _ => {}
    }
}

/// Takes them away again, from the states that are only passed on.
fn restore(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.shift_remove(NEWER);
            map.values_mut().for_each(restore);
        }
        Value::Array(list) => list.iter_mut().for_each(restore),
        _ => {}
    }
}

#[test]
fn an_older_caller_reads_a_newer_daemon() -> Result<(), WireError> {
    for it in frozen().filter(|it| ["event", "reply"].contains(&it.kind)) {
        let mut newer: Value = serde_json::from_str(it.text)?;
        extend(&mut newer);
        let newer = newer.to_string();
        if it.text.contains(r#""event":"gap""#) {
            // The framework's own type is closed.
            assert!(Event::parse(&newer).is_err());
        } else if let Some(mut written) = read_and_write(&it, &newer)? {
            restore(&mut written);
            assert_eq!(written.to_string(), it.text, "{}", it.name);
        }
    }
    let event = r#"{"protocol":"bar-api","version":2,"stream":"media.changed","event":"moved","subscription_id":"s","data":7}"#;
    assert_eq!(Event::parse(event)?, None);
    let stream = event.replace("media.changed", "new.changed");
    assert_eq!(Event::parse(&stream.replace("moved", "changed"))?, None);
    assert_eq!(ErrorCode::parse("newer-code"), None);
    let other = event.replace(r#""version":2"#, r#""version":3"#);
    assert!(matches!(
        Event::parse(&other),
        Err(WireError::OtherApi { version: 3, .. })
    ));
    let snapshot: Snapshot = serde_json::from_value(json!({"new": {"available": true}}))?;
    assert_eq!(snapshot.others["new"]["available"], true);
    Ok(())
}

#[test]
fn the_example_of_every_method_is_a_call() {
    for name in methods() {
        let example = method_example(name).expect(name);
        check_params(name, example.clone()).expect(name);
        let method = typed(name).expect(name);
        let written = (method.call)(&example.to_string()).expect(name);
        assert_eq!(written, example, "{name}");
    }
    assert_eq!(method_example("new.method"), None);
    let unknown = check_params("new.method", json!({}));
    assert!(matches!(unknown, Err(CallError::UnknownMethod)));
}

/// Each table says to the compiler who answers it, and [`Component`] says it to the daemons.
#[test]
fn a_method_is_tied_to_the_daemon_that_answers_it() {
    for name in methods() {
        let owners = Component::ALL.iter().filter(|it| it.owns_method(name));
        let owners: Vec<_> = owners.map(|it| it.name()).collect();
        assert_eq!(method_sockets(name), owners, "{name}");
    }
    assert!(method_sockets("new.method").is_empty());
}

#[test]
fn a_finished_operation_has_the_answer_of_its_method() {
    let read = |name: &str| {
        let line = frozen().find(|it| it.name.ends_with(name)).expect(name);
        read_result::<operations::Status>(API, line.text).unwrap()
    };
    let limited = read("operationFinished.battery.setProtection.limited");
    let changed = limited.result::<battery::SetProtection>().unwrap().unwrap();
    assert!(!changed.operation.unwrap().verified);
    let unknown = read("operationUnknown").result::<battery::SetProtection>();
    let Some(Err(WireError::Refused(refusal))) = unknown else {
        panic!("{unknown:?}");
    };
    let code = ErrorCode::parse(&refusal.code);
    assert_eq!(code, Some(ErrorCode::OutcomeUnknown));
    let running = read_result::<operations::Cancel>(
        API,
        frozen()
            .find(|it| it.name.ends_with("operationCancelled"))
            .unwrap()
            .text,
    );
    assert!(
        running
            .unwrap()
            .result::<battery::SetProtection>()
            .is_none()
    );
}

#[test]
fn a_form_may_send_what_it_has() {
    let draft = frozen().find(|it| it.name == "request displayLayout.preview draft");
    let draft: Value = serde_json::from_str(draft.unwrap().text).unwrap();
    assert_eq!(draft["outputs"][0]["x"], "1536");
    assert_eq!(draft["outputs"][0]["width"], 3840);
    let preview: displays::layout::Preview = serde_json::from_value(draft).unwrap();
    let [output] = &preview.outputs[..] else {
        panic!("{preview:?}");
    };
    assert_eq!((output.x, output.y, output.scale), (1536, -40, 1.5));
    let written = json!(output);
    assert!(written.get("width").is_none(), "{written}");
}

/// A list is read as the fields of a struct. Then the refusal has the name of the type in
/// it and the number of its fields, as with the types that the daemon had of its own.
#[test]
fn a_list_as_parameters_is_refused_as_before() {
    for (method, reason) in [
        (
            "notifications.snoozeSharing",
            "struct Request with 2 elements",
        ),
        ("notifications.setReading", "struct Request with 2 elements"),
        (
            "notifications.contextAction",
            "struct Request with 4 elements",
        ),
        ("battery.operation.start", "struct Start with 2 elements"),
        ("battery.operation.status", "struct Lookup with 1 element"),
        ("displayLayout.preview", "struct Preview with 2 elements"),
        ("displayLayout.confirm", "struct Token with 1 element"),
        ("displayFocus.set", "struct Patch with 1 element"),
        ("displayPolicy.set", "struct DisplayPolicy with 1 element"),
    ] {
        let refusal = (typed(method).unwrap().call)("[]").unwrap_err().to_string();
        let expected = format!("invalid length 0, expected {reason}");
        assert!(refusal.contains(&expected), "{method}: {refusal}");
    }
}
