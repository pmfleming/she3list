//! What the types say beyond their fields.
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, Daemon},
};
use update_api::{
    UpdateActions, UpdateDaemon, UpdateObservations, UpdatePolicy, UpdateReader, actions, examples,
    generations::Page,
    observations,
    pending::valid_plan,
    policy, reader,
    runs::{JobState, Lane, Outcome, Phase, RunRecord, valid_run_id},
    session::{Generation, Method},
};

/// Whoever reads "ready" as "installed" does not look whether it works.
#[test]
fn only_an_actual_change_counts_as_activated() {
    let run = |status, phase, changed| {
        let mut run = examples::run();
        run.job.status = status;
        run.job.phase = phase;
        run.components[0].changed = changed;
        run
    };
    use JobState::{Completed, Failed, Interrupted, Running};
    for (status, phase, changed, expected) in [
        (Completed, Phase::Activated, true, Outcome::Activated),
        (Completed, Phase::Activated, false, Outcome::Current),
        (Completed, Phase::Ready, true, Outcome::Ready),
        (Completed, Phase::Staged, true, Outcome::Staged),
        (Completed, Phase::Queued, true, Outcome::Queued),
        (Completed, Phase::Stale, false, Outcome::Blocked),
        (Failed, Phase::Activated, true, Outcome::Partial),
        (Failed, Phase::Activated, false, Outcome::Failed),
        (Interrupted, Phase::Building, true, Outcome::Interrupted),
        (Running, Phase::Building, true, Outcome::Running),
    ] {
        assert_eq!(run(status, phase, changed).outcome(), expected);
    }
    let system = RunRecord {
        lane: Lane::System,
        ..run(Completed, Phase::Activated, false)
    };
    assert_eq!(system.outcome(), Outcome::Activated);
}

#[test]
fn names_cannot_be_paths_or_arguments() {
    for id in ["", "../run", "a/b", "-", "bad\nrun", &"a".repeat(161)] {
        assert!(!valid_run_id(id), "{id:?}");
    }
    assert!(valid_run_id("boot-123-456-789"));
    for plan in [
        "",
        "0123456789ABCDEF",
        "0123456789abcdef0",
        "../../etc/passwd",
        "0123456789abcde\n",
    ] {
        assert!(!valid_plan(plan), "{plan:?}");
    }
    assert!(valid_plan("0123456789abcdef"));
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    for method in Method::ALL {
        let mode = method.policy().unwrap().execution;
        let expected = match method {
            Method::SetPackagePolicy | Method::SetBuilds | Method::RunAction | Method::Open => {
                ExecutionMode::Effect
            }
            _ => ExecutionMode::Read,
        };
        assert_eq!(mode, expected, "{}", method.name());
    }
    // The worker that reads can only read.
    for method in reader::Method::ALL {
        assert_eq!(method.policy().unwrap().execution, ExecutionMode::Read);
    }
    for method in observations::Method::ALL {
        assert_eq!(method.policy().unwrap().execution, ExecutionMode::Read);
    }
}

/// The daemon has to have an answer of its own before its caller stops waiting.
#[test]
fn the_worker_has_less_time_than_the_daemon() {
    let inner = (reader::Method::ALL.iter().map(|it| it.policy()))
        .chain(observations::Method::ALL.iter().map(|it| it.policy()))
        .chain(actions::Method::ALL.iter().map(|it| it.policy()))
        .chain(policy::Method::ALL.iter().map(|it| it.policy()));
    let longest = inner.map(|it| it.unwrap().ack_budget_ms).max().unwrap();
    for outer in Method::ALL {
        assert!(longest < outer.policy().unwrap().ack_budget_ms);
    }
}

#[test]
fn each_page_comes_through_as_it_was() {
    for page in Page::ALL {
        let sent = examples::generation_page(*page);
        let body = Generation::write_answer(&Ok(sent.clone())).unwrap();
        assert_eq!(Generation::read_answer(&body).unwrap(), Ok(sent));
    }
}

#[test]
fn the_socket_is_that_of_the_update_daemon() {
    assert_eq!(UpdateDaemon::SOCKET, "update-daemon");
    assert_eq!(UpdateDaemon::OPENING.name.as_str(), "update-api");
    assert_eq!(UpdateReader::OPENING, UpdateDaemon::OPENING);
    // The sockets that the units of root have.
    assert_eq!(UpdateObservations::SOCKET, "nixos-update-observations");
    assert_eq!(UpdateActions::SOCKET, "nixos-update-actions");
    assert_eq!(UpdatePolicy::SOCKET, "nixos-package-policy");
}
