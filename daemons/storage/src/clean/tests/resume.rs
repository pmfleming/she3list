// Interrupted removals, owners, triggers and the order files go in.
use super::*;

#[test]
fn a_full_disk_does_not_stop_deletion_or_turn_it_into_a_failure() {
    let (_temp, config, modules) = node_modules();
    let checkpoint = state::checkpoint(&config);
    {
        let _full = Full::on(&["running.json", "history.json"]);
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        let run = run(
            &config,
            &snapshot,
            Trigger::Shutdown,
            at,
            &idle,
            &until_deadline,
        );
        assert_eq!(run.removed, 4, "{:?}", run.details);
        assert_eq!(files(&modules), 0);
        assert!(run.error.is_empty() && !run.cancelled);
        assert!(noted(&run, "Progress checkpoint not saved"));
        assert!(noted(&run, "History not saved"));
        assert!(!checkpoint.exists() && history(&config).is_empty());
    }
    // Only history full: the finished result waits in the checkpoint and is
    // recovered once, as finished rather than interrupted.
    let (_temp, config, _) = node_modules();
    let checkpoint = state::checkpoint(&config);
    let run = {
        let _full = Full::on(&["history.json"]);
        interrupt(&config)
    };
    assert!(noted(&run, "History not saved"));
    let saved: Run = state::load(&checkpoint).unwrap().unwrap();
    assert_eq!(
        (saved.id.as_str(), saved.finished_at),
        (run.id.as_str(), run.finished_at)
    );
    state::recover(&config).unwrap();
    state::recover(&config).unwrap();
    let recorded = history(&config);
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        (recorded[0].id.as_str(), recorded[0].removed),
        (run.id.as_str(), 1)
    );
    assert!(!noted(&recorded[0], "Previous cleanup interrupted"));
    // A checkpoint whose run already reached history is not recorded twice.
    state::save(&checkpoint, &recorded[0]).unwrap();
    state::recover(&config).unwrap();
    assert_eq!(history(&config).len(), 1);
    assert!(!checkpoint.exists());
    // A dead run's checkpoint that cannot be recorded yet survives the next
    // cleanup unchanged, and is recorded once space returns.
    let dead = Run {
        id: "dead".into(),
        removed: 7,
        ..Default::default()
    };
    state::save(&checkpoint, &dead).unwrap();
    {
        let _full = Full::on(&["history.json"]);
        assert!(noted(&manual(&config, &idle), "An earlier interrupted"));
    }
    let kept: Run = state::load(&checkpoint).unwrap().unwrap();
    assert_eq!((kept.id.as_str(), kept.removed), ("dead", 7));
    state::recover(&config).unwrap();
    let recorded = history(&config);
    assert_eq!(recorded[0].id, "dead");
    assert!(recorded[0].cancelled);
    assert_eq!(recorded.iter().filter(|r| r.id == "dead").count(), 1);
}

#[test]
fn an_interrupted_removal_is_finished_first_despite_looking_freshly_written() {
    let (_temp, config, modules) = node_modules();
    let run = interrupt(&config);
    assert!(run.timed_out && run.cancelled);
    assert_eq!(run.removed, 1);
    assert_eq!(run.partial, vec![modules.clone()]);
    assert_eq!(files(&modules), 3);
    let pending = state::interrupted(&config).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, "node-modules");
    // Stopped again while finishing it: still pending, from its last unlink.
    let run = interrupt(&config);
    assert_eq!((run.removed, files(&modules)), (1, 2));
    assert_eq!(run.partial, vec![modules.clone()]);
    assert!(run.resumed.is_empty() && noted(&run, "still partially removed"));
    let again = state::interrupted(&config).unwrap();
    assert_eq!(again.len(), 1);
    assert!(again[0].at_ns > pending[0].at_ns);
    // The bug: the unlinks made the broken cache look warm.
    let fresh = measured(&config, now(), &idle);
    assert!(!fresh.candidates[0].eligible);
    // A manual cleanup with nothing selected still finishes it first.
    let run = manual(&config, &idle);
    assert_eq!(run.resumed, vec![modules.clone()], "{:?}", run.details);
    assert_eq!(run.removed, 2);
    assert_eq!(files(&modules), 0);
    assert!(modules.is_dir(), "the cache root itself is kept");
    assert!(modules.parent().unwrap().join("package.json").exists());
    assert!(state::interrupted(&config).unwrap().is_empty());
    let recorded = history(&config);
    assert_eq!(recorded[0].resumed, vec![modules.clone()]);
    assert_eq!(recorded[2].partial, vec![modules]);
}

#[test]
fn resumption_keeps_every_other_guard_and_forgets_changed_caches() {
    // A tool in use defers it; the marker stays and nothing is deleted.
    let (_temp, config, modules) = node_modules();
    interrupt(&config);
    let run = manual(&config, &|_| true);
    assert_eq!((run.skipped, files(&modules)), (1, 3));
    assert_eq!(state::interrupted(&config).unwrap().len(), 1);
    // Written after the interruption: no longer ours to finish.
    std::thread::sleep(Duration::from_millis(50));
    fs::write(modules.join("pkg/new.js"), "installed again").unwrap();
    let run = manual(&config, &idle);
    assert_eq!(run.removed, 0, "{:?}", run.details);
    assert_eq!(files(&modules), 4);
    assert!(state::interrupted(&config).unwrap().is_empty());

    // Forgotten and left untouched once it no longer qualifies.
    type Change = fn(&mut Config, &Path);
    let changes: [(&str, Change, usize); 3] = [
        (
            "no longer recognizable as node_modules",
            |_, modules| fs::remove_file(modules.with_file_name("package-lock.json")).unwrap(),
            3,
        ),
        (
            "pinned since",
            |config, modules| {
                config.policy.excluded_projects = vec![modules.parent().unwrap().into()];
            },
            3,
        ),
        (
            "replaced by a new directory at the same path",
            |_, modules| {
                fs::rename(modules, modules.with_file_name("old")).unwrap();
                fs::create_dir_all(modules.join("pkg")).unwrap();
                fs::write(modules.join("pkg/a.js"), "fresh").unwrap();
            },
            1,
        ),
    ];
    for (case, change, left) in changes {
        let (_temp, mut config, modules) = node_modules();
        interrupt(&config);
        change(&mut config, &modules);
        let run = manual(&config, &idle);
        assert_eq!((run.removed, files(&modules)), (0, left), "{case}");
        assert!(state::interrupted(&config).unwrap().is_empty(), "{case}");
    }

    // An unrecordable or unreadable marker leaves today's behavior:
    // nothing resumes.
    let (_temp, config, modules) = node_modules();
    let run = {
        let _full = Full::on(&["resume.json"]);
        interrupt(&config)
    };
    assert!(noted(&run, "waits for a later scan"));
    assert!(state::interrupted(&config).unwrap().is_empty());
    manual(&config, &idle);
    assert_eq!(files(&modules), 3);
    let (_temp, config, modules) = node_modules();
    interrupt(&config);
    fs::write(state::directory(&config).join("resume.json"), "{").unwrap();
    assert!(noted(
        &manual(&config, &idle),
        "Interrupted cleanups unavailable"
    ));
    assert_eq!(files(&modules), 3);
}

#[test]
fn an_owner_scoped_cleanup_touches_only_the_named_owners_caches_and_markers() {
    // Two owners (workspace roots), each with a node_modules of four files.
    let (_temp, mut config, projects) = node_modules();
    let work = config.home.join("Work/web/node_modules");
    fs::create_dir_all(work.join("pkg")).unwrap();
    for manifest in ["package.json", "package-lock.json"] {
        fs::write(work.with_file_name(manifest), "{}").unwrap();
    }
    for name in ["a.js", "b.js", "c.js", "d.js"] {
        fs::write(work.join("pkg").join(name), name).unwrap();
    }
    config.workspace_roots.push(config.home.join("Work"));
    let owner = |root: &str| vec![config.home.join(root)];
    // The first in plan order, Projects', is left half-removed.
    interrupt(&config);
    let marked = state::interrupted(&config).unwrap();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].project, owner("Projects")[0]);
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    assert!(snapshot.candidates.iter().all(|c| c.eligible));
    let only = |owners: &[PathBuf]| {
        let _operation = state::lock(&config).unwrap();
        let cleanup = Cleanup {
            owners: Owners::Only(owners),
            activity: &idle,
            available: &plenty,
            ..Cleanup::live(&config)
        };
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(&config.policy, &snapshot, Trigger::Manual, &cancel, 30, at);
        run.unwrap()
    };
    // Work alone: Projects' selected cache and its marker stay as they were.
    let run = only(&owner("Work"));
    assert_eq!((run.removed, run.skipped), (4, 0), "{:?}", run.details);
    assert!(run.resumed.is_empty());
    assert_eq!((files(&work), files(&projects)), (0, 3));
    assert_eq!(state::interrupted(&config).unwrap(), marked);
    // Projects: its marker is finished, and nothing else is left.
    let run = only(&owner("Projects"));
    assert_eq!(run.resumed, vec![projects.clone()], "{:?}", run.details);
    assert_eq!(files(&projects), 0);
    assert!(state::interrupted(&config).unwrap().is_empty());
}

#[test]
fn an_interrupted_cargo_profile_is_finished_after_its_units_are_gone() {
    let (_temp, config, profile) = checked_profile();
    // Stopped while pruning directories: build/ is gone, examples/ is not.
    let expired = |_| !profile.join("build").exists();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    let stopped = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
    assert_eq!(stopped.partial, vec![profile.clone()], "{stopped:?}");
    assert!(profile.join("examples").is_dir());
    assert!(measured(&config, at, &idle).candidates.is_empty());
    // Its lock set and the marker's root identity are enough to finish it.
    let finished = manual(&config, &idle);
    assert_eq!(finished.resumed, vec![profile.clone()], "{finished:?}");
    assert!(!profile.join("examples").exists());
    for name in [".cargo-build-lock", ".cargo-lock"] {
        assert!(profile.join(name).is_file(), "{name}");
    }
    assert!(state::interrupted(&config).unwrap().is_empty());
    // A lock set alone is never a fresh candidate.
    let candidate = crate::model::Candidate {
        path: profile.clone(),
        kind: "cargo".into(),
        ..Default::default()
    };
    assert!(!caches::recognized(&config, &candidate));
    assert!(caches::resumable(&config, &candidate));
}

#[test]
fn a_selection_that_is_no_longer_recognized_is_preserved() {
    let (_temp, config, modules) = node_modules();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    fs::remove_file(modules.with_file_name("package-lock.json")).unwrap();
    let run = run(
        &config,
        &snapshot,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!((run.removed, run.skipped), (0, 1));
    assert!(noted(&run, "Preserved unrecognized path"));
    assert_eq!(files(&modules), 4);
}

#[test]
fn each_trigger_has_its_own_time_cap_and_opt_in() {
    let (_temp, config, modules) = node_modules();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    // Unattended runs while the machine is up need their own opt-in.
    let (off, on) = (config.policy.attended_only(), config.policy.clone());
    let on = Policy {
        auto_enabled: true,
        shutdown_enabled: true,
        ..on
    };
    for (trigger, seconds) in [
        (Trigger::Manual, 300),
        (Trigger::Shutdown, 45),
        (Trigger::Pressure, 600),
        (Trigger::Housekeeping, 600),
    ] {
        let deadline = Cell::new(None);
        let expired = |limit: Instant| {
            deadline.set(Some(limit));
            true
        };
        let cleanup = Cleanup {
            config: &config,
            owners: Owners::All,
            activity: &idle,
            expired: &expired,
            available: &plenty,
            proc: Path::new("/proc"),
            slice: crate::clean::SLICE,
        };
        let cancel = AtomicBool::new(false);
        let _operation = state::lock(&config).unwrap();
        let started = Instant::now();
        let run = cleanup.run(&off, &snapshot, trigger, &cancel, u64::MAX, at);
        let run = run.unwrap();
        assert_eq!(run.trigger, trigger.name());
        assert_eq!(
            deadline.get().is_none(),
            trigger.unattended(),
            "{trigger:?}"
        );
        let run = cleanup.run(&on, &snapshot, trigger, &cancel, u64::MAX, at);
        assert!(run.unwrap().timed_out, "{trigger:?}");
        let limit = deadline.get().unwrap() - started;
        let cap = Duration::from_secs(seconds);
        assert!(
            limit >= cap && limit < cap + Duration::from_secs(5),
            "{trigger:?}"
        );
        assert_eq!(files(&modules), 4);
    }
}

#[test]
fn a_removal_stopped_at_any_file_leaves_no_fingerprint_without_its_output() {
    for legacy in [true, false] {
        let (_temp, _, profile) = build_script_profile(legacy);
        let files = tree_files(&profile).len();
        let mut stopped_at = std::collections::BTreeSet::new();
        // The candidate loop checks once, then once per file, kept or not.
        for checks in 2..=files {
            let (_temp, config, profile) = build_script_profile(legacy);
            let before = tree_files(&profile);
            let calls = Cell::new(0);
            let expired = |_| {
                calls.set(calls.get() + 1);
                calls.get() > checks
            };
            let at = now() + 31 * DAY;
            let snapshot = measured(&config, at, &idle);
            let run = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
            stopped_at.insert(run.removed);
            let after = tree_files(&profile);
            let fingerprint = |path: &&PathBuf| crate::clean::fingerprint(&profile, path);
            let left = after.iter().filter(fingerprint).count();
            let gone: Vec<_> = before.difference(&after).collect();
            let outputs_gone = gone.iter().filter(|p| !fingerprint(p)).count();
            assert!(
                left == 0 || outputs_gone == 0,
                "legacy {legacy}: {left} fingerprints left, {gone:?} gone"
            );
        }
        // Every point between the first and the last unlink was tried.
        let locks = if legacy { 1 } else { 3 };
        assert!(
            stopped_at.is_superset(&(1..files - locks).collect()),
            "{stopped_at:?}"
        );
    }
}
