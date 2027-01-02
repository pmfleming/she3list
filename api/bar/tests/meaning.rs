//! What the types on the socket say beyond their fields.
use bar_api::{
    activity::{self, ActivityDaemon, agenda, calendar, location},
    compositor::{
        self, CompositorDaemon,
        displays::{self, DisplaysChanged, layout, profiles},
        workspaces,
    },
    notifications::{
        self, NotificationDaemon,
        active::{NotificationActiveChanged, NotificationActiveState, ToastDeck},
        center, history,
        settings::{self, Pause},
    },
    power::{
        PowerDaemon, battery, examples, operations, profile,
        sleep::{self, Action},
    },
    status::{self, BarDaemon, audio, brightness, media, search, theme},
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch},
    socket::Event,
};

#[test]
fn the_socket_is_that_of_the_daemon_and_the_name_that_of_the_messages() {
    assert_eq!(BarDaemon::SOCKET, "bar-daemon");
    assert_eq!(PowerDaemon::SOCKET, "power-daemon");
    assert_eq!(ActivityDaemon::SOCKET, "activity-daemon");
    assert_eq!(NotificationDaemon::SOCKET, "notification-daemon");
    assert_eq!(CompositorDaemon::SOCKET, "compositor-daemon");
    assert_eq!(PowerDaemon::OPENING.name.as_str(), "bar-api");
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_of_the_power_daemon_says_what_it_does() {
    fn mode(policy: Option<shelllist_daemon_core::MethodPolicy>) -> ExecutionMode {
        policy.expect("a policy").execution
    }
    for method in battery::Method::ALL {
        let expected = match method {
            battery::Method::BatteryHistory => ExecutionMode::Read,
            _ => ExecutionMode::Effect,
        };
        assert_eq!(mode(method.policy()), expected, "{}", method.name());
    }
    for method in operations::Method::ALL {
        let expected = match method {
            operations::Method::Start => ExecutionMode::Operation,
            operations::Method::Status => ExecutionMode::Read,
            operations::Method::Cancel => ExecutionMode::Effect,
        };
        assert_eq!(mode(method.policy()), expected, "{}", method.name());
    }
    for method in profile::Method::ALL {
        assert_eq!(mode(method.policy()), ExecutionMode::Effect);
    }
    for method in sleep::Method::ALL {
        assert_eq!(mode(method.policy()), ExecutionMode::Effect);
    }
}

#[test]
fn what_becomes_of_a_change_follows_its_answer() {
    let then = operations::Method::Start.then();
    assert_eq!(then, Some(operations::Stream::Going));
    let name = <operations::Start as CallThen>::Then::NAME;
    assert_eq!(name, "battery.operation");
    let operation = examples::operation();
    assert_eq!(operation.is_over(), operation.outcome.is_some());
}

/// A state has its number on both sides, and whoever reads only the state does not see it.
#[test]
fn a_state_is_told_with_its_number() {
    let state = examples::snapshot().battery;
    let sent = battery::BatteryChanged::write_state(&state).unwrap();
    let read = battery::BatteryChanged::read_event(&sent).unwrap();
    assert_eq!(read, Event::State(state.clone()));
    assert_eq!(state.percentage, examples::battery().percentage);
}

/// Hours and words that the daemon takes from here.
#[test]
fn a_window_has_its_hours_and_an_action_its_name() {
    let hours = battery::Window::ALL.map(battery::Window::hours);
    assert_eq!(hours, [6, 24, 168]);
    let names = [Action::Lock, Action::Suspend, Action::Hibernate].map(Action::as_str);
    assert_eq!(names, ["lock", "suspend", "hibernate"]);
}

/// A week with a point every minute, which is fifteen times what the daemon keeps.
#[test]
fn the_longest_history_fits_its_answer() {
    let mut view = examples::battery_history();
    view.history.points = vec![view.history.points[0].clone(); 7 * 24 * 60];
    let answer = battery::BatteryHistory::write_answer(&Ok(view)).unwrap();
    assert!(answer.length() < battery::BatteryHistory::MOST_ANSWER / 4);
}

/// A snapshot has all its streams at once, and each of them may be as large as its event.
#[test]
fn a_snapshot_has_room_for_the_largest_state_of_every_stream() {
    macro_rules! room {
        ($snapshot:ty: $($stream:ty),+) => {{
            let streams = 0u64 $(+ u64::from(<$stream>::MOST_EVENT))+;
            let most = u64::from(<$snapshot>::MOST_ANSWER);
            assert!(most >= streams, "{}: {most} < {streams}", <$snapshot>::NAME);
        }};
    }
    use bar_api::power;
    room!(power::Snapshot: battery::BatteryChanged, profile::PowerProfileChanged,
        sleep::PowerSleepChanged, sleep::SleepPolicyChanged);
    room!(activity::Snapshot: activity::ActivityChanged, location::TimezoneChanged);
    room!(notifications::Snapshot: NotificationActiveChanged, settings::NotificationsChanged);
    room!(compositor::Snapshot: workspaces::WorkspacesChanged, compositor::WorkAreaChanged,
        compositor::PreferencesChanged, DisplaysChanged);
    room!(status::Snapshot: media::MediaChanged, audio::AudioChanged,
        brightness::BrightnessChanged, status::HardwareChanged, theme::ThemeChanged);
}

/// Hyprland may say 16 MiB at once, and most of that can be the titles of windows.
#[test]
fn the_most_workspaces_fit_their_event_and_the_snapshot() {
    let mut all = compositor::examples::snapshot();
    let mut workspace = all.workspaces.state.workspaces[0].clone();
    workspace.last_window_title = "x".repeat(15 * 1024);
    all.workspaces.state.workspaces = vec![workspace; 1024];
    let event = workspaces::WorkspacesChanged::write_state(&all.workspaces).unwrap();
    assert!(event.length() > 15 * 1024 * 1024);
    compositor::Snapshot::write_answer(&Ok(all)).unwrap();
}

/// Every player that is told, and each text of it as long as the daemon keeps one.
#[test]
fn the_most_players_fit_their_event() {
    let x = |bytes: u32| "x".repeat(bytes as usize);
    let mut state = status::examples::snapshot().media;
    let player = media::MediaPlayer {
        id: x(255),
        identity: x(media::MOST_TEXT),
        desktop_entry: x(media::MOST_TEXT),
        title: x(media::MOST_TEXT),
        artist: x(media::MOST_TEXT),
        album: x(media::MOST_TEXT),
        art_url: x(media::MOST_ART),
        source: Some(media::MediaSource {
            url: x(8192),
            service: None,
        }),
        ..state.players[0].clone()
    };
    state.state.players = vec![player; media::MOST_PLAYERS as usize];
    let event = media::MediaChanged::write_state(&state).unwrap();
    assert!(event.length() < media::MediaChanged::MOST_EVENT);
}

/// As many as logind keeps, and each text as long as the daemon keeps one.
#[test]
fn what_programs_ask_of_the_power_daemon_fits_its_events() {
    let text = "x".repeat(bar_api::power::MOST_TEXT as usize);
    let mut all = examples::snapshot();
    let inhibitor = sleep::SleepInhibitor {
        what: text.clone(),
        who: text.clone(),
        why: text.clone(),
        mode: "block".into(),
        uid: u32::MAX,
        pid: u32::MAX,
    };
    all.power_sleep.state.inhibitors = vec![inhibitor; sleep::MOST_INHIBITORS as usize];
    let event = sleep::PowerSleepChanged::write_state(&all.power_sleep).unwrap();
    assert!(event.length() < sleep::PowerSleepChanged::MOST_EVENT);
    let hold = profile::PowerProfileHold {
        application_id: text.clone(),
        profile: text.clone(),
        reason: text,
    };
    all.power_profile.state.active_holds = vec![hold; profile::MOST_HOLDS as usize];
    let event = profile::PowerProfileChanged::write_state(&all.power_profile).unwrap();
    assert!(event.length() < profile::PowerProfileChanged::MOST_EVENT / 4);
}

/// 100 entries, each with the longest texts that the daemon keeps. The notes are not in a list.
#[test]
fn the_longest_page_of_the_agenda_fits_its_answer() {
    let x = |bytes| "x".repeat(bytes);
    let mut page = agenda::List::result_example().unwrap();
    let record = agenda::Summary {
        id: x(512),
        source_id: x(512),
        source_uid: Some(x(512)),
        title: x(4096),
        event: Some(agenda::EventSummary {
            status: x(128),
            location: x(8192),
        }),
        task: Some(agenda::TaskSummary {
            priority: 9,
            status: x(128),
            completed: true,
            completed_unix_ms: Some(1),
        }),
        ..page.items[0].clone()
    };
    page.items = vec![record; 100];
    let answer = agenda::List::write_answer(&Ok(page)).unwrap();
    assert!(answer.length() < agenda::List::MOST_ANSWER / 8);
}

/// Who asks for a change and goes away does not stop it, and what the daemon only reads for
/// somebody ends with him.
#[test]
fn every_method_of_the_activity_daemon_says_what_it_does() {
    let reads = [
        "activity.snapshot",
        "activity.queryRange",
        "agenda.list",
        "agenda.get",
        "agenda.markers",
        "agenda.receipt",
        "agenda.schedule",
        "locations.search",
        "location.status",
    ];
    let all = [
        activity::Method::ALL
            .iter()
            .map(|it| (it.name(), it.policy()))
            .collect::<Vec<_>>(),
        agenda::Method::ALL
            .iter()
            .map(|it| (it.name(), it.policy()))
            .collect(),
        calendar::Method::ALL
            .iter()
            .map(|it| (it.name(), it.policy()))
            .collect(),
        location::Method::ALL
            .iter()
            .map(|it| (it.name(), it.policy()))
            .collect(),
    ];
    for (name, policy) in all.concat() {
        let read = policy.expect("a policy").execution == ExecutionMode::Read;
        assert_eq!(read, reads.contains(&name), "{name}");
    }
}

/// The store of the daemon and the location service have these names, whatever the socket has.
#[test]
fn what_is_kept_is_read_as_before() {
    let record = serde_json::json!({
        "id": "local:1", "kind": "task", "source_id": "local", "source_uid": null, "revision": 1,
        "title": "Write release", "notes": "", "links": [],
        "schedule": {"mode": "date", "start_date": null, "end_date": null, "start_unix_ms": null,
            "end_unix_ms": null, "timezone": null},
        "created_unix_ms": 1, "modified_unix_ms": 1,
        "capabilities": {"write": true, "delete": true, "complete": true},
        "event": null, "task": {"priority": 7},
    });
    // A receipt of an older daemon leaves out what was not deleted.
    let receipt = serde_json::json!({
        "item": record, "catalog_revision": 2, "request_id": "create-1",
    });
    let read: agenda::MutationResult = serde_json::from_value(receipt).unwrap();
    assert_eq!(read.deleted_id, None);
    assert_eq!(read.item.unwrap().task.unwrap().priority, 7);
    let more = serde_json::json!({"name": "Porto", "timezone": "Europe/Lisbon", "latitude": 41.1,
        "longitude": -8.6, "height": 90});
    assert!(serde_json::from_value::<location::Place>(more).is_err());
    // The store knows a change that comes twice by these letters.
    let item = agenda::NewItem::new(agenda::ItemKind::Event, "Plan");
    assert_eq!(
        serde_json::to_string(&item).unwrap(),
        concat!(
            r#"{"kind":"event","title":"Plan","notes":"","links":[],"#,
            r#""schedule":{"mode":"date","start_date":null,"end_date":null,"#,
            r#""start_unix_ms":null,"end_unix_ms":null,"timezone":null},"#,
            r#""event":null,"task":null}"#
        )
    );
}

/// Whoever asks for a change and goes away does not stop it. Who only asks what a deletion
/// would take has changed nothing.
#[test]
fn every_method_of_the_notification_daemon_says_what_it_does() {
    let reads = [
        "notifications.snapshot",
        "notifications.list",
        "notifications.queryHistory",
        "notifications.prepareDelete",
        "notifications.queryCenter",
    ];
    macro_rules! policies {
        ($($module:ident),+) => {
            [$($module::Method::ALL.iter().map(|it| (it.name(), it.policy())).collect::<Vec<_>>()),+]
        };
    }
    use notifications::active;
    for (name, policy) in policies!(notifications, active, settings, history, center).concat() {
        let read = policy.expect("a policy").execution == ExecutionMode::Read;
        assert_eq!(read, reads.contains(&name), "{name}");
    }
}

/// 200 notifications of the largest size, and each once more in a stack.
#[test]
fn the_most_notifications_fit_their_event_and_their_answer() {
    let mut large = notifications::examples::notification();
    large.body = "x".repeat(128 * 1024);
    let records = vec![large; 200];
    let state = NotificationActiveState {
        notifications: records.clone(),
        toast_decks: vec![ToastDeck {
            monitor: "DP-1".into(),
            key: "desktop:com.example.Chat".into(),
            records,
        }],
        ..NotificationActiveState::default()
    };
    let mut all = notifications::examples::snapshot();
    all.active.state = state;
    let event = NotificationActiveChanged::write_state(&all.active).unwrap();
    assert!(event.length() < NotificationActiveChanged::MOST_EVENT);
    let answer = notifications::Snapshot::write_answer(&Ok(all)).unwrap();
    assert!(answer.length() < notifications::Snapshot::MOST_ANSWER);
}

#[test]
fn every_view_and_every_pause_is_read_as_it_was_written() {
    for page in notifications::examples::center_pages() {
        let sent = center::QueryCenter::write_answer(&Ok(page.clone())).unwrap();
        assert_eq!(center::QueryCenter::read_answer(&sent).unwrap(), Ok(page));
    }
    let minutes = [Pause::QuarterHour, Pause::Hour, Pause::WhileSharing].map(Pause::minutes);
    assert_eq!(minutes, [Some(15), Some(60), None]);
}

/// A change goes on when its caller goes away.
#[test]
fn every_method_of_the_compositor_daemon_says_what_it_does() {
    let reads = [
        "compositor.snapshot",
        "workspace.context",
        "workspace.operation.get",
    ];
    let of = |name: &'static str, policy: Option<shelllist_daemon_core::MethodPolicy>| {
        let read = policy.expect("a policy").execution == ExecutionMode::Read;
        assert_eq!(read, reads.contains(&name), "{name}");
    };
    for method in compositor::Method::ALL {
        of(method.name(), method.policy());
    }
    for method in workspaces::Method::ALL {
        of(method.name(), method.policy());
    }
    for method in displays::Method::ALL {
        of(method.name(), method.policy());
    }
}

/// 32 profiles of 16 displays, and each display with more modes than there are.
#[test]
fn the_most_displays_fit_their_event_and_their_answers() {
    let mut all = compositor::examples::snapshot();
    let state = &mut all.displays.state;
    let mut output = state.outputs[0].clone();
    output.modes = vec![output.modes[0].clone(); 512];
    state.outputs = vec![output; 16];
    let settings = vec![compositor::examples::setting(); 16];
    let layout = layout::Layout {
        outputs: settings.clone(),
    };
    let profile = profiles::Profile {
        layout,
        ..state.layout.profiles.items[0].clone()
    };
    state.layout.profiles.items = vec![profile; 32];
    state.configured_outputs = settings;
    let event = DisplaysChanged::write_state(&all.displays).unwrap();
    assert!(event.length() < DisplaysChanged::MOST_EVENT / 2);
    let answer = displays::ResetFocus::write_answer(&Ok(all.displays.state.clone())).unwrap();
    assert!(answer.length() < displays::ResetFocus::MOST_ANSWER / 2);
    let answer = compositor::Snapshot::write_answer(&Ok(all)).unwrap();
    assert!(answer.length() < compositor::Snapshot::MOST_ANSWER / 2);
}

/// The journal and the files of the daemon have these names, whatever the socket has.
#[test]
fn what_the_compositor_daemon_keeps_is_read_as_before() {
    let status = |name| serde_json::from_value::<workspaces::CloseStatus>(name);
    let still_open = status(serde_json::json!("still-open")).unwrap();
    assert_eq!(still_open, workspaces::CloseStatus::StillOpen);
    assert!(still_open.is_over());
    assert!(!status(serde_json::json!("waiting")).unwrap().is_over());
    // Of an older daemon, which did not know most of it.
    let setting = serde_json::json!({
        "name": "DP-1", "mode": "1920x1080@60", "x": 0, "y": 0, "scale": 1, "transform": 0,
        "enabled": true, "advanced": {"vrr": null},
    });
    let setting: layout::Setting = serde_json::from_value(setting).unwrap();
    assert_eq!(setting.relative, None);
    let mut more = serde_json::to_value(&setting).unwrap();
    more["brightness"] = 3.into();
    assert!(serde_json::from_value::<layout::Setting>(more).is_err());
}

/// A change goes on when its caller goes away. To keep a list for a caller is no change: it
/// goes with that caller.
#[test]
fn every_method_of_the_bar_daemon_says_what_it_does() {
    let reads = [
        "bar.snapshot",
        "theme.resolve",
        "search.catalog",
        "search.query",
        "search.release",
    ];
    macro_rules! policies {
        ($($module:ident),+) => {
            [$($module::Method::ALL.iter().map(|it| (it.name(), it.policy())).collect::<Vec<_>>()),+]
        };
    }
    for (name, policy) in policies!(status, media, audio, brightness, theme, search).concat() {
        let read = policy.expect("a policy").execution == ExecutionMode::Read;
        assert_eq!(read, reads.contains(&name), "{name}");
    }
}

/// As many entries as a list may have, with as much text as the daemon keeps of them.
#[test]
fn the_largest_list_fits_its_request_and_its_answer() {
    let most = search::MOST_ITEMS as usize;
    let text = search::MOST_BYTES / most - size_of::<search::Item>() - 8;
    let item = search::Item {
        key: "12345678".into(),
        title: "x".repeat(text),
        ..search::Item::default()
    };
    let list = search::Catalog {
        owner: "x".repeat(search::MOST_OWNER as usize),
        revision: u64::MAX,
        items: vec![item; most],
    };
    assert!(search::Keep::write_params(&list).is_ok());
    let keys = vec!["x".repeat(search::MOST_BYTES / most); most];
    let answer = search::Rank::write_answer(&Ok(search::Found { keys })).unwrap();
    assert!(answer.length() < search::Rank::MOST_ANSWER);
}

/// A theme as it is written everywhere else.
#[test]
fn a_colour_has_its_three_parts_and_its_usual_name() {
    let teal = theme::Colour::new(0x00_85_77);
    assert_eq!((teal.red, teal.green, teal.blue), (0, 0x85, 0x77));
    assert_eq!(teal.to_string(), "#008577");
}
