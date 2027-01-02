//! What the types say beyond their fields.
use app_api::{
    AppDaemon,
    applications::{Execute, Method, Operation, Query, Stream},
    examples,
    model::{OperationStatus, PlacementStatus},
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch, lost},
    socket::{CannotWrite, Refused, Unknown},
};

/// Two outcomes, and whoever reads the second one as the first launches an application twice.
#[test]
fn a_launch_can_succeed_while_its_placement_is_unavailable() {
    let operation = examples::operation(OperationStatus::Completed);
    assert!(operation.status.is_over());
    assert_eq!(operation.launch_backend.as_deref(), Some("uwsm-app"));
    let placement = operation.placement.clone().unwrap();
    assert_eq!(placement.status, PlacementStatus::Unavailable);
    assert_eq!(placement.workspace_id, "3");
    // It is the same on the other side of the socket.
    let sent = Operation::write_state(&operation).unwrap();
    let read = Operation::read_event(&sent).unwrap();
    assert_eq!(read, shelllist_daemon_core::socket::Event::State(operation));
}

#[test]
fn an_operation_is_over_in_every_way_but_two() {
    use OperationStatus::{Accepted, Cancelled, Completed, Failed, Running, Unknown};
    assert!([Accepted, Running].iter().all(|it| !it.is_over()));
    assert!(
        [Completed, Failed, Cancelled, Unknown]
            .iter()
            .all(|it| it.is_over())
    );
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    for method in Method::ALL {
        let policy = method.policy();
        let mode = policy
            .unwrap_or_else(|| panic!("{}", method.name()))
            .execution;
        let expected = match method {
            Method::Execute => ExecutionMode::Operation,
            Method::Refresh
            | Method::CancelOperation
            | Method::ChoosePersistence
            | Method::AnswerHistory
            | Method::UpdateSettings => ExecutionMode::Effect,
            _ => ExecutionMode::Read,
        };
        assert_eq!(mode, expected, "{}", method.name());
    }
}

#[test]
fn what_becomes_of_an_operation_follows_its_answer() {
    assert_eq!(Method::Execute.then(), Some(Stream::Operation));
    assert_eq!(<Execute as CallThen>::Then::NAME, "applications.operation");
    assert_eq!(Execute::NAME, "applications.execute");
}

#[test]
fn the_socket_is_that_of_the_app_daemon() {
    assert_eq!(AppDaemon::SOCKET, "app-daemon");
    assert_eq!(AppDaemon::OPENING.name.as_str(), "app-api");
}

/// One byte decides, and whoever asked is told which of the two it was.
#[test]
fn an_answer_may_be_as_large_as_its_limit_and_not_a_byte_larger() {
    let most = Query::MOST_ANSWER as usize;
    // With a long comment already, so that the length of its length does not change.
    let page = |comment: usize| {
        let mut page = examples::page();
        page.applications[0].identity.comment = "a".repeat(comment);
        Ok(page)
    };
    let begun = most - 64 * 1024;
    let rest = most - Query::write_answer(&page(begun)).unwrap().length() as usize;

    let largest = Query::write_answer(&page(begun + rest)).unwrap();
    assert_eq!(largest.length() as usize, most);
    assert_eq!(Query::read_answer(&largest).unwrap(), page(begun + rest));

    let error = Query::write_answer(&page(begun + rest + 1)).unwrap_err();
    assert_eq!(error, CannotWrite::TooLarge);
    assert_eq!(
        Query::read_answer(&lost(error)).unwrap(),
        Err(Refused::Unknown(Unknown::TooLarge))
    );
}
