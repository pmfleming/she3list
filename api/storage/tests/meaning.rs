//! What the types say beyond their fields.
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, Daemon},
    socket::{Never, Refused},
};
use std::path::PathBuf;
use storage_api::{
    StorageDaemon, examples,
    model::{About, Advisory, Detail, Leftover, Policy, RootsIn, State, Trigger},
    params::{CleanParams, MOST_OWNERS},
    storage::{self, Clean, Method},
};

/// The field and the rule as the daemon says them, or `None` when the policy holds.
fn broken(change: impl FnOnce(&mut Policy)) -> Option<(String, String)> {
    let mut policy = Policy::default();
    change(&mut policy);
    match policy.check::<Never>() {
        Ok(()) => None,
        Err(Refused::Invalid { field, rule }) => {
            Some((field.as_str().to_owned(), format!("{rule:?}")))
        }
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn nothing_is_deleted_by_itself_until_the_owner_says_so() {
    let policy = Policy::default();
    assert!(!policy.shutdown_enabled && !policy.auto_enabled && !policy.units_enabled);
    assert!(Trigger::Manual.permitted(&policy) && !Trigger::Manual.unattended());
    for trigger in [Trigger::Shutdown, Trigger::Pressure, Trigger::Housekeeping] {
        assert!(!trigger.permitted(&policy), "{trigger:?}");
        assert!(trigger.unattended(), "{trigger:?}");
    }
    let shutdown = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    assert!(Trigger::Shutdown.permitted(&shutdown) && !Trigger::Pressure.permitted(&shutdown));
    let auto = Policy {
        auto_enabled: true,
        ..Policy::default()
    };
    assert!(Trigger::Housekeeping.permitted(&auto) && !Trigger::Shutdown.permitted(&auto));
}

/// Each limit at both ends: the last number that is allowed, and the first that is not.
#[test]
fn every_number_of_a_policy_has_two_limits() {
    type Number = fn(&mut Policy) -> &mut u64;
    // The target may not be below the floor, so the floor is moved with both of them.
    let numbers: [(&str, Number, u64, u64); 8] = [
        (
            "project_budget_gib",
            |it| &mut it.project_budget_gib,
            1,
            4096,
        ),
        ("shared_budget_gib", |it| &mut it.shared_budget_gib, 1, 1024),
        ("min_free_gib", |it| &mut it.min_free_gib, 1, 65536),
        ("target_free_gib", |it| &mut it.target_free_gib, 1, 65536),
        ("warm_hours", |it| &mut it.warm_hours, 1, 720),
        ("retention_days", |it| &mut it.retention_days, 1, 365),
        (
            "log_retention_days",
            |it| &mut it.log_retention_days,
            1,
            365,
        ),
        (
            "unit_retention_days",
            |it| &mut it.unit_retention_days,
            2,
            365,
        ),
    ];
    for (name, number, least, most) in numbers {
        let set = |value: u64| {
            broken(|policy| {
                match name {
                    "min_free_gib" => policy.target_free_gib = 65536,
                    "target_free_gib" => policy.min_free_gib = 1,
                    _ => {}
                }
                *number(policy) = value;
            })
        };
        assert_eq!(set(least), None, "{name}");
        assert_eq!(set(most), None, "{name}");
        let rule = format!("Range {{ least: {least}, most: {most} }}");
        let refused = Some((name.to_owned(), rule));
        assert_eq!(set(least - 1), refused, "{name}");
        assert_eq!(set(most + 1), refused, "{name}");
    }
}

#[test]
fn a_target_is_not_below_the_floor_and_pins_are_plain_paths() {
    let below = broken(|policy| policy.target_free_gib = policy.min_free_gib - 1);
    let rule = "Against { other: min_free_gib }".to_owned();
    assert_eq!(below, Some(("target_free_gib".into(), rule)));
    assert_eq!(
        broken(|policy| policy.target_free_gib = policy.min_free_gib),
        None
    );

    let pins = |paths: Vec<&str>| {
        broken(|policy| policy.excluded_projects = paths.into_iter().map(Into::into).collect())
    };
    assert_eq!(pins(vec!["/a"; 128]), None);
    let (field, rule) = pins(vec!["/a"; 129]).unwrap();
    assert_eq!(field, "excluded_projects");
    assert_eq!(rule, "Length { least: 0, most: 128 }");
    for path in ["a", "", "/a/../b"] {
        let refused = Some(("excluded_projects".to_owned(), "Form".to_owned()));
        assert_eq!(pins(vec!["/a", path]), refused, "{path}");
    }
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    for method in Method::ALL {
        let policy = method.policy();
        let expected = match method {
            Method::State | Method::Inventory | Method::History => ExecutionMode::Read,
            Method::Scan | Method::Clean | Method::Cancel | Method::SetPolicy => {
                ExecutionMode::Effect
            }
        };
        assert_eq!(
            policy.map(|it| it.execution),
            Some(expected),
            "{}",
            method.name()
        );
    }
}

#[test]
fn the_socket_is_that_of_the_storage_daemon() {
    assert_eq!(StorageDaemon::SOCKET, "storage-daemon");
    assert_eq!(StorageDaemon::OPENING.name.as_str(), "storage-api");
}

/// A person can mark every session there is, with the longest usual names.
#[test]
fn a_request_can_name_every_owner_there_can_be() {
    let owner = |number: usize| {
        format!("/tmp/claude-1000/-home-user-Projects-example-{number:0>40}/{number:0>36}").into()
    };
    let all = CleanParams {
        owners: Some((0..MOST_OWNERS).map(owner).collect()),
        ..CleanParams::all("1767139200000000000-4711")
    };
    let body = Clean::write_params(&all).unwrap();
    assert!(body.length() <= Clean::MOST_PARAMS, "{}", body.length());
}

/// The most of everything that the daemon puts into a state, each path as long as one can be.
#[test]
fn a_state_arrives_with_the_most_that_can_be_in_it() {
    let path = || PathBuf::from("/".repeat(4096));
    let sentence = || Some(format!("{}{}", "x".repeat(4096 + 255), "x".repeat(1000)));
    let most = examples::state();
    let leftover = Leftover {
        path: Some(path()),
        at: path(),
        owner: Some(path()),
        ..most.leftovers[0].clone()
    };
    let places = [
        RootsIn::Workspace,
        RootsIn::Tmp,
        RootsIn::Home,
        RootsIn::Elsewhere,
        RootsIn::Dangling,
        RootsIn::Unreadable,
    ];
    let detail = Detail {
        path: path(),
        count: u64::MAX,
        bytes: Some(u64::MAX),
    };
    let advisory = |place| Advisory {
        about: About::NixGcRoots(place),
        details: vec![detail.clone(); 8],
        ..most.advisories[0].clone()
    };
    let most = State {
        error: sentence(),
        switched_off: sentence(),
        cannot_clean: sentence(),
        no_reserve: sentence(),
        policy: Policy {
            excluded_projects: vec![path(); Policy::MOST_EXCLUDED as usize],
            ..most.policy.clone()
        },
        leftovers: vec![leftover; 64],
        leftovers_left_out: usize::MAX,
        advisories: places.map(advisory).into(),
        ..most.clone()
    };
    let answer = Ok(most);
    let body = storage::State::write_answer(&answer).unwrap();
    assert!(storage::State::read_answer(&body).unwrap() == answer);
    // Far from the limit, so nothing of it has to be counted more closely.
    let (length, limit) = (body.length(), storage::State::MOST_ANSWER);
    assert!(4 * length < limit, "{length} of {limit}");
}
