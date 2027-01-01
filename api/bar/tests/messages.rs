//! What one side writes, the other reads as the same; and every method and stream has
//! its type, its example and its daemon.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    path::Path,
};

use bar_api::{
    API, Call, CallError, ClientMessage, ClientRequest, Component, Publication, Snapshot, State,
    WireError, activity, check_params, displays,
    events::{Data, Event},
    examples, method_example, method_sockets, methods, notifications,
    power::{battery, operations, profile, sleep},
    publication::project,
    read_body, read_result,
    replies::{ErrorCode, attach_snapshot, error, read_snapshot, success},
    snapshot, status, stream,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use shelllist_daemon_core::wire::Gap;

/// What has no type yet. The plan in `README.md` says when it gets one.
const LATER_STREAMS: &[&str] = &[
    stream::WORKSPACES,
    stream::WORKAREA,
    stream::COMPOSITOR,
    stream::UPDATES,
];

#[test]
fn every_stream_is_typed_or_planned() {
    for name in bar_api::STREAMS {
        let typed = State::STREAMS.contains(name);
        assert_ne!(typed, LATER_STREAMS.contains(name), "{name}");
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

fn event(stream: &str, data: Data) -> Event {
    Event {
        stream: stream.into(),
        subscription_id: "subscription-1".into(),
        data,
    }
}

fn read_event(event: &Event) -> Result<Option<Event>, WireError> {
    Event::parse(&event.clone().into_value().to_string())
}

#[test]
fn every_state_arrives_as_it_was_sent() -> Result<(), WireError> {
    let states = examples::snapshot().into_states();
    let streams: Vec<_> = states.iter().map(|(stream, _)| *stream).collect();
    assert_eq!(streams, State::STREAMS, "an example of every state");
    for (stream, state) in states {
        for data in [Data::Subscribed(state.clone()), Data::Changed(state)] {
            let sent = event(stream, data);
            assert_eq!(read_event(&sent)?.as_ref(), Some(&sent), "{stream}");
        }
    }
    Ok(())
}

/// Nor does a state need what is optional: each of these is the one before a daemon knows
/// anything.
#[test]
fn an_empty_state_arrives_as_it_was_sent() -> Result<(), WireError> {
    fn check<T: Default + Debug + PartialEq + Serialize + DeserializeOwned>()
    -> Result<(), WireError> {
        let publication = Publication {
            epoch: "e".into(),
            revision: 1,
            previous_epoch: None,
        };
        let sent = project(&T::default(), Some(&publication));
        let read: bar_api::Published<T> = serde_json::from_str(&sent.to_string())?;
        assert_eq!(read.state, T::default());
        assert_eq!(read.publication, publication);
        Ok(())
    }
    check::<activity::ActivityState>()?;
    check::<activity::location::TimezoneState>()?;
    check::<status::audio::AudioState>()?;
    check::<status::brightness::BrightnessState>()?;
    check::<status::media::MediaState>()?;
    check::<status::osd_hardware::OsdHardwareState>()?;
    check::<status::theme::ThemeRoles>()?;
    check::<battery::BatteryState>()?;
    check::<profile::PowerProfileState>()?;
    check::<sleep::PowerSleepState>()?;
    check::<sleep::SleepPolicyState>()?;
    check::<displays::DisplayPolicyState>()?;
    check::<notifications::active::NotificationActiveState>()?;
    check::<notifications::settings::NotificationState>()
}

#[test]
fn a_caller_learns_how_much_it_missed() -> Result<(), WireError> {
    let sent = event(stream::AUDIO, Data::Gap(Gap::lagged(u64::MAX)));
    assert_eq!(read_event(&sent)?, Some(sent));
    Ok(())
}

/// Whose connection on the bus a player has is no business of the callers.
#[test]
fn the_owner_of_a_player_is_not_sent() {
    let mut media = examples::media();
    media.players[0].owner = ":1.42".into();
    let sent = project(&media, None).to_string();
    assert!(!sent.contains(":1.42"));
    let read: status::media::MediaState = serde_json::from_str(&sent).unwrap();
    assert_eq!(read, examples::media());
}

#[test]
fn what_a_newer_daemon_sends_is_passed_over() -> Result<(), WireError> {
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
fn a_caller_can_tell_every_refusal_by_its_code() {
    for code in ErrorCode::ALL {
        let text = error(*code, "Example").to_string();
        let Err(WireError::Refused(refusal)) = read_body::<Value>(API, &text) else {
            panic!("{text}");
        };
        assert_eq!(ErrorCode::parse(&refusal.code), Some(*code));
        assert_eq!(refusal.message, "Example");
    }
}

/// The published states come beside the body of a reply that has a field called like them.
#[test]
fn the_published_state_comes_beside_a_reply() -> Result<(), WireError> {
    let all = examples::snapshot();
    let states = json!(all);
    let mut reply = success(json!({"theme": 1, "media": 2, "other": 3}));
    attach_snapshot(&mut reply, |stream| states[stream.snapshot_key].clone());
    let beside = read_snapshot(&reply.to_string())?;
    let expected = Snapshot {
        theme: all.theme,
        media: all.media,
        ..Snapshot::default()
    };
    assert_eq!(beside, Some(expected));

    for mut reply in [
        success(json!({"other": 3})),
        error(ErrorCode::ValidationError, "No"),
    ] {
        let before = reply.clone();
        attach_snapshot(&mut reply, |_| unreachable!());
        assert_eq!(reply, before);
    }
    Ok(())
}

/// Writes the answers of a method as the daemon does and reads them as a caller does.
/// Gives its name.
fn answers<C: Call>(
    reply: impl Fn(C::Result) -> Value,
    results: impl IntoIterator<Item = C::Result>,
) -> &'static str
where
    C::Result: Clone + Debug + PartialEq + DeserializeOwned,
{
    for result in results {
        let text = reply(result.clone()).to_string();
        let read = read_result::<C>(API, &text).expect(C::NAME);
        assert_eq!(read, result, "{}", C::NAME);
    }
    C::NAME
}

macro_rules! answers {
    ($($module:ident :: $method:ident => $results:expr;)+) => {
        vec![$(answers::<$module::$method>(
            |result| success($module::$method::reply(result)),
            $results,
        )),+]
    };
}

#[test]
fn every_answer_arrives_as_it_was_sent() {
    let states = examples::snapshot();
    let media = examples::media();
    let activity = examples::activity();
    let control = examples::location_control();
    let place = control.effective_place.clone().unwrap();
    let saved = activity::location::Saved {
        id: "city:porto".into(),
        activity: activity.clone(),
    };
    let displays = examples::display_policy();
    let notifications = examples::notifications();
    let audio = examples::audio();
    let brightness = examples::brightness();
    let profile = examples::power_profile();
    let policy = examples::sleep_policy();
    let accepted = |operation| {
        [sleep::Accepted {
            power_sleep: examples::power_sleep(),
            operation,
        }]
    };
    let changed = battery::Changed {
        battery: examples::battery(),
        operation: Some(battery::ThresholdOutcome {
            battery_id: "BAT0".into(),
            start_percent: 75,
            end_percent: 80,
            verified: true,
        }),
    };
    let restored = battery::Changed {
        operation: None,
        ..changed.clone()
    };
    use notifications::Operation as Done;
    let names = answers! {
        snapshot::ReadSnapshot => [states, Snapshot {
            others: BTreeMap::from([("updates".into(), json!({"available": true}))]),
            ..Snapshot::default()
        }];
        status::MediaOperation => [
            status::media::Operation {
                operation: "seek".into(),
                player_id: Some("org.mpris.MediaPlayer2.example".into()),
                offset_seconds: Some(-10),
                media: Some(media),
            },
            status::media::Operation {
                operation: "play".into(),
                player_id: None,
                offset_seconds: None,
                media: None,
            },
        ];
        status::ConfigureTheme => [Default::default()];
        status::ResolveTheme => [Default::default()];
        status::AdjustAudio => [audio.clone()];
        status::SetAudioMuted => [audio.clone()];
        status::SetInputMuted => [audio];
        status::AdjustBrightness => [brightness.clone()];
        status::SetBrightness => [brightness];
        activity::Refresh => [activity::Refreshed {
            activity,
            operation: activity::RefreshOperation { state: activity::RefreshState::Accepted },
        }];
        activity::SearchLocations => [vec![place], vec![]];
        activity::AddLocation => [saved.clone()];
        activity::RemoveLocation => [saved];
        activity::LocationStatus => [control.clone()];
        activity::SetManualLocation => [control.clone()];
        activity::ReturnToAutomaticLocation => [control.clone()];
        activity::DetectLocation => [control.clone()];
        activity::ResumeLocation => [control];
        activity::QueryRange => [examples::activity_range()];
        activity::CreateTodo => [examples::todo()];
        activity::CompleteTodo => [examples::todo()];
        activity::DeleteTodo => ["task-1".to_owned()];
        activity::ListAgenda => [examples::agenda_list()];
        activity::GetItem => [activity::agenda::Item {
            item: examples::agenda_record(),
            catalog_revision: 4,
        }];
        activity::CreateItem => [examples::agenda_mutation()];
        activity::PatchItem => [examples::agenda_mutation()];
        activity::DeleteItem => [activity::agenda::MutationResult {
            item: None,
            deleted_id: Some("item-1".into()),
            ..examples::agenda_mutation()
        }];
        activity::MarkDays => [examples::agenda_markers()];
        activity::ReadReceipt => [Some(examples::agenda_mutation()), None];
        activity::ReadSchedule => [examples::agenda_record().schedule];
        displays::EditProfiles => [displays.clone()];
        displays::SetPolicy => [displays.clone()];
        displays::SetFocus => [displays.clone()];
        displays::ResetFocus => [displays.clone()];
        displays::PreviewLayout => [displays.clone()];
        displays::ConfirmLayout => [displays.clone()];
        displays::RevertLayout => [displays];
        notifications::TogglePanel => [Done::TogglePanel];
        notifications::ToggleDnd => [Done::ToggleDnd { enabled: true }];
        notifications::SetDnd => [notifications.clone()];
        notifications::SetAppPolicy => [notifications.clone()];
        notifications::PrepareDelete => [notifications::DeleteConfirmation {
            token: "token".into(),
            count: 3,
            app_key: Some("com.example.Chat".into()),
            selected: Some(examples::position()),
            expires_unix_ms: 1_766_400_060_000,
        }];
        notifications::Delete => [
            notifications::Deletion::Cancelled { cancelled: true },
            notifications::Deletion::Deleted { deleted: 3 },
        ];
        notifications::List => [vec![examples::notification_entry()]];
        notifications::QueryCenter => examples::center_pages();
        notifications::QueryHistory => [examples::history_page()];
        notifications::Dismiss => [Done::Dismiss { id: 42 }];
        notifications::SnoozeSharing => [notifications.clone()];
        notifications::ContextAction => [true];
        notifications::SetSettings => [notifications];
        notifications::SetReading => [true, false];
        notifications::Clear => [Done::Clear { closed: 2 }];
        notifications::ClearGroup => [Done::ClearGroup { group_key: "group".into(), closed: 2 }];
        notifications::Snooze => [Done::Snooze { id: 42, until_unix_ms: 1_766_400_060_000 }];
        notifications::InvokeAction => [Done::InvokeAction { id: 42, action_key: "default".into() }];
        notifications::SendReply => [Done::Reply { id: 42 }];
        battery::BatteryHistory => [examples::battery_history()];
        battery::SetThresholds => [changed.clone()];
        battery::SetProtection => [changed.clone()];
        battery::ChargeOnce => [changed.clone()];
        battery::SetChargingInhibited => [changed.clone()];
        battery::StartCalibration => [changed.clone()];
        battery::CancelCalibration => [changed];
        battery::SetAlertPolicy => [restored];
        operations::Start => [operation(None)];
        operations::Status => [operation(Some(success(json!({"verified": true}))))];
        operations::Cancel => [operation(None)];
        profile::SetProfile => [profile.clone()];
        profile::ResumeAutomatic => [profile.clone()];
        profile::SetBatteryAware => [profile.clone()];
        profile::SetActionEnabled => [profile];
        sleep::Lock => accepted(Some(sleep::Action::Lock));
        sleep::Suspend => accepted(Some(sleep::Action::Suspend));
        sleep::Hibernate => accepted(Some(sleep::Action::Hibernate));
        sleep::SetKeepAwake => accepted(None);
        sleep::SetPolicy => [policy.clone()];
        sleep::Idle => accepted(None);
        sleep::CancelCritical => [policy.clone()];
        sleep::SetCriticalPolicy => [policy];
    };
    let answered: BTreeSet<_> = names.into_iter().collect();
    assert_eq!(answered, methods().collect(), "an answer of every method");
}

/// Reads parameters, and writes them as a caller does.
fn called<C: Call>(params: &Value) -> Value
where
    C::Params: Serialize + DeserializeOwned,
{
    let params: C::Params = serde_json::from_value(params.clone()).expect(C::NAME);
    let message = ClientMessage::call::<C>("1", &params, None).unwrap();
    let line = serde_json::to_string(&message).unwrap();
    let read: ClientMessage = serde_json::from_str(&line).unwrap();
    let ClientRequest::Call { method, params, .. } = read.request else {
        panic!("{line}");
    };
    assert_eq!(method, C::NAME);
    serde_json::from_str(params.get()).unwrap()
}

#[test]
fn the_example_of_every_method_is_a_call() {
    for name in methods() {
        check_params(name, method_example(name).expect(name)).expect(name);
    }
    assert_eq!(method_example("new.method"), None);
    let unknown = check_params("new.method", json!({}));
    assert!(matches!(unknown, Err(CallError::UnknownMethod)));
}

#[test]
fn a_call_is_read_as_it_was_written() {
    fn example<C: Call>()
    where
        C::Params: Serialize + DeserializeOwned,
    {
        let example = method_example(C::NAME).expect(C::NAME);
        assert_eq!(called::<C>(&example), example, "{}", C::NAME);
    }
    // One of each kind: nothing, a few fields, a list, a tagged choice, and a form.
    example::<sleep::Suspend>();
    example::<status::MediaOperation>();
    example::<activity::CreateItem>();
    example::<displays::EditProfiles>();
    example::<displays::PreviewLayout>();
    for change in [
        json!({"operation": "update", "name": "Desk", "renamed": "Office", "required": ["DP-1"], "priority": 5, "plugged": true, "lid_closed": null}),
        json!({"operation": "remove", "name": "Desk"}),
        json!({"operation": "automatic", "enabled": true}),
        json!({"operation": "fallback", "name": null}),
        json!({"operation": "preview", "name": "Desk"}),
    ] {
        assert_eq!(called::<displays::EditProfiles>(&change), change);
    }
}

#[test]
fn a_caller_may_leave_out_what_is_usual() {
    use notifications::{center::CenterQuery, history::HistoryQuery};
    let query: CenterQuery = serde_json::from_value(json!({"view": "timeline"})).unwrap();
    assert_eq!((query.page, query.group_similar), (1, true));
    let query: HistoryQuery = serde_json::from_value(json!({})).unwrap();
    assert_eq!(query.limit, 50);
    let todo: activity::calendar::CompleteTodoRequest =
        serde_json::from_value(json!({"id": "task-1"})).unwrap();
    assert!(todo.completed);
    for everything in [json!({}), Value::Null] {
        let params: snapshot::SnapshotParams = serde_json::from_value(everything).unwrap();
        assert_eq!(params.streams, None);
    }
    let params = json!({"streams": []});
    let params: snapshot::SnapshotParams = serde_json::from_value(params).unwrap();
    assert_eq!(params.streams, Some(vec![]), "nothing is not everything");
}

fn operation(response: Option<Value>) -> operations::Operation {
    operations::Operation {
        id: "battery-operation-1".into(),
        state: match response {
            Some(_) => operations::OperationState::Finished,
            None => operations::OperationState::Running,
        },
        cancellation_requested: true,
        response,
        retention_ms: 300_000,
    }
}

#[test]
fn a_finished_operation_has_the_answer_of_its_method() {
    let limited = battery::Changed {
        battery: examples::battery(),
        operation: Some(battery::ThresholdOutcome {
            battery_id: "BAT0".into(),
            start_percent: 75,
            end_percent: 80,
            verified: false,
        }),
    };
    let reply = battery::SetProtection::reply(limited.clone());
    let finished = operation(Some(success(reply)));
    let changed = finished.result::<battery::SetProtection>();
    assert_eq!(changed.unwrap().unwrap(), limited);

    let unknown = operation(Some(error(ErrorCode::OutcomeUnknown, "Example")));
    let Some(Err(WireError::Refused(refusal))) = unknown.result::<battery::SetProtection>() else {
        panic!("{unknown:?}");
    };
    assert_eq!(
        ErrorCode::parse(&refusal.code),
        Some(ErrorCode::OutcomeUnknown)
    );

    let running = operation(None).result::<battery::SetProtection>();
    assert!(running.is_none());
}

/// As a form has it: numbers as text, and what the daemon said about the display.
fn draft(field: &str, value: Value) -> serde_json::Result<displays::layout::Preview> {
    let mut output = json!({
        "name": "DP-1", "mode": "3840x2160@120.00Hz", "x": "1536", "y": " -40 ", "scale": "1.5",
        "transform": 1, "enabled": true, "mirror_of": "", "match_connector": true,
        "relative": {"reference": "eDP-1", "side": "above", "alignment": "start", "gap": 0},
        "advanced": {"vrr": false, "bit_depth": 8, "color": "srgb"},
        "modes": [], "internal": false, "width": 3840, "height": 2160,
    });
    output[field] = value;
    serde_json::from_value(json!({"baseline": "baseline-desk", "outputs": [output]}))
}

#[test]
fn a_form_may_send_what_it_has() {
    let preview = draft("relative", Value::Null).unwrap();
    let [output] = &preview.outputs[..] else {
        panic!("{preview:?}");
    };
    assert_eq!((output.x, output.y, output.scale), (1536, -40, 1.5));
    assert_eq!(output.advanced.bit_depth, Some(8));
    assert_eq!(output.relative, None);
}

#[test]
fn a_form_is_refused_when_it_is_not_finished() {
    for (field, value) in [
        ("x", json!(0.5)),
        ("scale", json!("")),
        ("scale", json!("large")),
        ("unknown", json!(true)),
        (
            "relative",
            json!({"reference": "eDP-1", "side": "under", "alignment": "start", "gap": 0}),
        ),
        ("advanced", json!({"unknown": true})),
    ] {
        assert!(draft(field, value.clone()).is_err(), "{field} {value}");
    }
    let nothing = json!({"baseline": "baseline-desk", "outputs": []});
    assert!(serde_json::from_value::<displays::layout::Preview>(nothing).is_err());
}
