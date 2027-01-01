//! What the types say beyond their fields.
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, Daemon},
    socket::{Never, Refused},
};
use storage_api::{
    StorageDaemon, examples,
    model::{Policy, Trigger},
    params::{CleanParams, MOST_OWNERS},
    storage::{Clean, Method},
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

#[test]
fn a_pin_holds_for_what_is_in_it_and_what_it_is_in_and_for_nothing_beside_it() {
    let policy = examples::policy();
    let pins = |path: &str| policy.pins(path.as_ref());
    assert!(pins("/home/user/Projects/kept") && pins("/home/user/Projects/kept/target"));
    assert!(pins("/home/user/Projects") && pins("/"));
    assert!(!pins("/home/user/Projects/kept-not") && !pins("/home/user/Projects/other/kept"));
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
