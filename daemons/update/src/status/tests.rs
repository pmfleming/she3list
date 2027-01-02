use super::{ListedTimer, Timer, jobs, known, reconcile_stale, staged, tool};
use crate::config::Config;
use shelllist_update_status::{JobState, Lane, Phase};
use update_api::{
    examples,
    generations::JobSeen,
    observations::LaneJob,
    overview::Fallback,
    software::{Applications, Installed, Inventory, Package, Tool},
};

/// A state folder with one completed run of the system lane.
fn completed_run() -> (tempfile::TempDir, Config) {
    let root = tempfile::tempdir().unwrap();
    let config = crate::test_config::config(root.path());
    let (_held, mut status) =
        crate::job::Status::start(&config.state_directory, &crate::job::Job::CheckOnly)
            .unwrap()
            .unwrap();
    status.finish_report(crate::job::Outcome::code(0)).unwrap();
    (root, config)
}
fn seen(config: &Config, lane: Lane) -> JobSeen {
    super::job(config, lane)
}

#[test]
fn each_lane_has_its_own_answer_and_a_broken_store_is_never_an_empty_one() {
    let (_root, config) = completed_run();
    let path = config
        .state_directory
        .join(shelllist_update_store::FILE_NAME);
    let JobSeen::Recorded(job) = seen(&config, Lane::System) else {
        panic!("it was recorded");
    };
    assert_eq!(job.status, JobState::Completed);
    let system = serde_json::to_string(&job).unwrap();
    shelllist_update_store::Store::open(&path, true, true)
        .unwrap()
        .replace(
            "jobs",
            &[
                ("system".into(), system),
                ("ai-tools".into(), "broken".into()),
            ],
        )
        .unwrap();
    assert!(matches!(
        seen(&config, Lane::System),
        JobSeen::Recorded(job) if job.status == JobState::Completed
    ));
    assert!(matches!(
        seen(&config, Lane::AiTools),
        JobSeen::Unreadable { .. }
    ));
    assert_eq!(seen(&config, Lane::AiToolsStale), JobSeen::NotRecorded);
    std::fs::write(&path, "broken").unwrap();
    let all = jobs(&config);
    assert_eq!(all.len(), Lane::ALL.len());
    for lane in all {
        assert!(
            matches!(lane.job, JobSeen::Unreadable { .. }),
            "{}",
            lane.lane
        );
    }
}
#[test]
fn a_run_whose_process_is_gone_was_interrupted() {
    let (_root, config) = completed_run();
    let mut job = examples::job();
    (job.status, job.phase) = (JobState::Running, Phase::Building);
    (job.boot_id, job.finished_at) = ("another start".into(), None);
    let path = config
        .state_directory
        .join(shelllist_update_store::FILE_NAME);
    shelllist_update_store::Store::open(&path, true, true)
        .unwrap()
        .replace(
            "jobs",
            &[("system".into(), serde_json::to_string(&job).unwrap())],
        )
        .unwrap();
    let JobSeen::Recorded(job) = seen(&config, Lane::System) else {
        panic!("it was recorded");
    };
    assert_eq!(job.status, JobState::Interrupted);
    assert_eq!(job.phase, Phase::Building);
    assert!(job.error.is_some());
}
#[test]
#[ignore = "manual resource audit; run alone with --ignored --nocapture"]
fn profile_update_jobs() {
    let (_root, config) = completed_run();
    let start = std::time::Instant::now();
    for _ in 0..100 {
        assert!(matches!(seen(&config, Lane::System), JobSeen::Recorded(_)));
    }
    println!(
        "100 three-lane job snapshots: {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
}
#[test]
fn an_update_that_worked_ends_the_warning_before_it_and_changes_nothing_else() {
    let job = |lane, phase, finished, error: Option<&str>| {
        let mut job = examples::job();
        (job.status, job.phase) = (JobState::Completed, phase);
        (job.finished_at, job.error) = (Some(finished), error.map(str::to_owned));
        LaneJob {
            lane,
            job: JobSeen::Recorded(Box::new(job)),
        }
    };
    let update = job(Lane::AiTools, Phase::Activated, 20, None);
    let warned = job(Lane::AiToolsStale, Phase::Stale, 10, Some("old warning"));
    let mut jobs = [update.clone(), warned.clone()];
    reconcile_stale(&mut jobs);
    assert_eq!(jobs[0], update);
    assert_eq!(
        jobs[1],
        job(Lane::AiToolsStale, Phase::Current, 10, None),
        "only the warning is gone"
    );
    let earlier = job(Lane::AiTools, Phase::Activated, 9, None);
    let mut jobs = [earlier.clone(), warned.clone()];
    reconcile_stale(&mut jobs);
    assert_eq!(jobs, [earlier, warned]);
}
#[test]
fn the_next_boot_is_staged_only_when_that_is_proven() {
    let (old, new) = (Some("/old"), Some("/new"));
    assert_eq!(staged(false, old, old, old), Some(false));
    assert_eq!(staged(false, old, new, new), Some(true));
    assert_eq!(staged(false, old, new, old), None);
    assert_eq!(staged(false, old, new, None), None);
    assert_eq!(staged(true, old, new, new), None, "it is under way");
    assert_eq!(staged(true, old, old, old), None);
    assert_eq!(staged(false, None, new, new), None);
    assert_eq!(staged(false, old, None, new), None);
}
#[test]
fn a_time_that_cannot_be_one_is_unknown() {
    assert_eq!(known(0), None);
    assert_eq!(known(253_402_300_799), Some(253_402_300_799));
    assert_eq!(known(253_402_300_800), None);
    for (micros, expected) in [
        (0, None),
        (999_999, None),
        (1_000_000, Some(1)),
        (u64::MAX, None),
        (253_402_300_800_000_000, None),
        (253_402_300_799_000_000, Some(253_402_300_799)),
    ] {
        let listed: Vec<ListedTimer> = serde_json::from_str(&format!(
            r#"[{{"next":{micros},"left":1,"last":null,"passed":0,"unit":"a.timer","activates":"a.service"}}]"#
        ))
        .unwrap();
        let timers: Vec<Timer> = listed.into_iter().map(Timer::from).collect();
        assert_eq!(timers[0].next_at, expected, "{micros}");
        assert_eq!(timers[0].last_at, None);
    }
}
#[test]
fn a_tool_keeps_its_own_version_beside_the_one_of_the_system() {
    let package = |name: &str, version: &str, tool: &str| Installed {
        package: Package {
            scope: "system".into(),
            name: name.into(),
            version: Some(version.into()),
            vendor_tool: Some(tool.into()),
            ..Package::default()
        },
        release: None,
    };
    let applications = Applications::Known(Inventory {
        active_system: "/nix/store/active".into(),
        observed_at: 100,
        packages: vec![
            package("t3code", "0.0.33", "t3"),
            package("other", "9.0", "pi"),
        ],
        total: 2,
    });
    let mut report = examples::software().tools.remove(0);
    (report.tool, report.installed_version) = (Tool::T3, Some("0.1.8".into()));
    let state = tool(report.clone(), &applications);
    assert_eq!(state.report, report);
    assert_eq!(
        state.fallbacks,
        Some(vec![Fallback {
            scope: "system".into(),
            version: Some("0.0.33".into())
        }])
    );
    let unknown = Applications::Unknown {
        why: "no inventory".into(),
    };
    assert_eq!(tool(report, &unknown).fallbacks, None);
}
