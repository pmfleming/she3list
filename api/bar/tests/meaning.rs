//! What the types on the socket say beyond their fields.
use bar_api::power::{
    PowerDaemon, battery, examples, operations, profile,
    sleep::{self, Action},
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch},
    socket::Event,
};

#[test]
fn the_socket_is_that_of_the_daemon_and_the_name_that_of_the_messages() {
    assert_eq!(PowerDaemon::SOCKET, "power-daemon");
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
