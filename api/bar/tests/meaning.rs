//! What the types on the socket say beyond their fields.
use bar_api::{
    activity::{self, ActivityDaemon, agenda, calendar, location},
    power::{
        PowerDaemon, battery, examples, operations, profile,
        sleep::{self, Action},
    },
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch},
    socket::Event,
};

#[test]
fn the_socket_is_that_of_the_daemon_and_the_name_that_of_the_messages() {
    assert_eq!(PowerDaemon::SOCKET, "power-daemon");
    assert_eq!(ActivityDaemon::SOCKET, "activity-daemon");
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
