// Removals that were stopped, owners, triggers and the order that things go in.
use super::*;

#[test]
fn a_full_disk_does_not_stop_deletion_or_turn_it_into_a_failure() {
    let (_temp, config, modules) = node_modules();
    let checkpoint = state::file(&config, Kept::Running);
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
        assert!(run.error.is_none() && !run.cancelled);
        assert!(noted(&run, "Progress checkpoint not saved"));
        assert!(noted(&run, "History not saved"));
        assert!(!checkpoint.exists() && history(&config).is_empty());
    }
    // Only history full: the finished result waits in the checkpoint and is
    // recovered once, as finished rather than interrupted.
    let (_temp, config, modules) = node_modules();
    let checkpoint = state::file(&config, Kept::Running);
    let run = {
        let _full = Full::on(&["history.json"]);
        interrupt(&config, &modules)
    };
    assert!(noted(&run, "History not saved"));
    let saved: Run = state::load(&config, Kept::Running).unwrap();
    assert_eq!(
        (saved.id.as_str(), saved.finished_at),
        (run.id.as_str(), run.finished_at)
    );
    state::recover(&config);
    state::recover(&config);
    let recorded = history(&config);
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        (recorded[0].id.as_str(), recorded[0].removed),
        (run.id.as_str(), 1)
    );
    assert!(!noted(&recorded[0], "Previous cleanup interrupted"));
    // A checkpoint whose run already reached history is not recorded twice.
    state::save(&config, Kept::Running, &recorded[0]);
    state::recover(&config);
    assert_eq!(history(&config).len(), 1);
    assert!(!checkpoint.exists());
    // A dead run's checkpoint that cannot be recorded yet survives the next
    // cleanup unchanged, and is recorded once space returns.
    let dead = Run {
        removed: 7,
        ..Run::begun("dead".into(), Trigger::Manual, 0)
    };
    state::save(&config, Kept::Running, &dead);
    {
        let _full = Full::on(&["history.json"]);
        assert!(noted(&manual(&config, &idle), "An earlier interrupted"));
    }
    let kept: Run = state::load(&config, Kept::Running).unwrap();
    assert_eq!((kept.id.as_str(), kept.removed), ("dead", 7));
    state::recover(&config);
    let recorded = history(&config);
    assert_eq!(recorded[0].id, "dead");
    assert!(recorded[0].cancelled);
    assert_eq!(recorded.iter().filter(|r| r.id == "dead").count(), 1);
}

#[test]
fn what_was_taken_out_is_deleted_by_the_next_cleanup_and_by_nothing_else() {
    let (_temp, config, modules) = node_modules();
    fs::hard_link(modules.join("pkg/b.js"), modules.join("pkg/lib/z.js")).unwrap();
    let run = interrupt(&config, &modules);
    assert!(run.timed_out && run.cancelled);
    assert_eq!((run.removed, &run.partial), (1, &vec![modules.clone()]));
    // It is out of its cache whole, and not deleted to the end.
    assert_eq!((files(&modules), on_its_way(&config)), (0, 4));
    let left = left_over(&config);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path, Some(modules.join("pkg")));
    assert_eq!(left[0].kind, Some(Kind::NodeModules));
    assert_eq!(left[0].owner, Some(config.workspace_roots[0].clone()));
    assert!(left[0].at.join("lib/d.js").exists());
    assert_eq!(left[0].waits_for, WaitsFor::Cleanup);
    // Another daemon finds it, and leaves it. So does a cleanup that is not permitted.
    assert_eq!(left_over(&config), left);
    let off = Config {
        policy: attended_only(&config.policy),
        ..config.clone()
    };
    let snapshot = measured(&off, now(), &idle);
    let unattended =
        |config: &Config, trigger| run_at(config, &snapshot, trigger, now(), &|_| false).removed;
    assert_eq!(unattended(&off, Trigger::Shutdown), 0);
    assert_eq!(left_over(&config), left);
    // The next one deletes it first, whether it finds anything else or not.
    let run = manual(&config, &|_| true);
    assert_eq!((run.removed, run.cancelled), (4, false), "{run:?}");
    assert_eq!(on_its_way(&config), 0);
    assert!(left_over(&config).is_empty());
    assert!(modules.is_dir(), "the cache root itself is kept");
}
fn run_at(
    config: &Config,
    snapshot: &Snapshot,
    trigger: Trigger,
    at: u64,
    expired: &dyn Fn(Instant) -> bool,
) -> Run {
    run(config, snapshot, trigger, at, &idle, expired)
}

#[test]
fn a_pressure_run_finishes_nothing_once_there_is_space_enough() {
    let (_temp, mut config, modules) = node_modules();
    interrupt(&config, &modules);
    config.policy.auto_enabled = true;
    let snapshot = measured(&config, now(), &idle);
    let pressure = |available: &dyn Fn(&Path) -> anyhow::Result<u64>| {
        let holder = Owner::assumed(&config);
        let cleanup = Cleanup {
            activity: &idle,
            available,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let trigger = Trigger::Pressure;
        let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 30, now());
        run.unwrap()
    };
    assert_eq!(pressure(&plenty).removed, 0);
    assert_eq!(on_its_way(&config), 3);
    // While there is not, it goes on with that first.
    assert_eq!(pressure(&|_| Ok(crate::model::GIB)).removed, 3);
    assert_eq!(on_its_way(&config), 0);
}

#[test]
fn what_is_left_in_a_cache_is_measured_and_judged_afresh() {
    let (_temp, config, modules) = node_modules();
    fs::create_dir(modules.join("second")).unwrap();
    fs::write(modules.join("second/e.js"), "e.js").unwrap();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    // Stopped between the two packages.
    let gone = |package: &str| !modules.join(package).exists();
    let expired = |_| gone("pkg") != gone("second") && on_its_way(&config) == 0;
    let stopped = run_at(&config, &snapshot, Trigger::Shutdown, at, &expired);
    let left = files(&modules);
    assert_eq!(stopped.removed + left, 5, "{stopped:?}");
    assert!(left == 1 || left == 4, "{stopped:?}");
    assert!(noted(&stopped, "waits for the next scan"), "{stopped:?}");
    // Nobody goes on with the rest. A program that has a file of it in its memory can change
    // that without a trace, so that it looks untouched says nothing.
    for trigger in [Trigger::Manual, Trigger::Shutdown] {
        let run = run_at(&config, &snapshot, trigger, at, &|_| false);
        assert_eq!((run.removed, run.skipped), (0, 1), "{run:?}");
    }
    assert_eq!(files(&modules), left);
    // And that is judged by its own age, which is none.
    let fresh = measured(&config, now(), &idle);
    assert_eq!(fresh.candidates[0].reason, Reason::Warm);
}

#[test]
fn what_somebody_writes_into_what_is_finished_later_goes_back() {
    use rustix::fs::{Mode, OFlags, openat};
    use std::io::Write as _;
    let (_temp, config, modules) = node_modules();
    // A program that runs all the time has the folder open, and every file of it.
    let folder = fs::File::open(modules.join("pkg")).unwrap();
    let names = ["a.js", "b.js", "c.js"];
    let open = |name: &str| {
        let path = modules.join("pkg").join(name);
        fs::File::options().write(true).open(path).unwrap()
    };
    let files_open = names.map(open);
    interrupt(&config, &modules);
    assert_eq!((files(&modules), on_its_way(&config)), (0, 3));
    for mut file in files_open {
        file.write_all(b"mine").unwrap();
    }
    let flags = OFlags::CREATE | OFlags::WRONLY;
    let made = openat(&folder, "new.js", flags, Mode::RUSR | Mode::WUSR);
    fs::File::from(made.unwrap()).write_all(b"mine").unwrap();
    let theirs = || {
        let of = |path: &Path| {
            let text = |it: &PathBuf| fs::read_to_string(it).is_ok_and(|it| it.starts_with("mine"));
            tree_files(path).iter().filter(|it| text(it)).count()
        };
        (of(&modules), of(&state::removals(&config)))
    };
    let before = theirs();
    assert!(before.0 == 0 && before.1 >= 3, "{before:?}");
    manual(&config, &idle);
    assert!(left_over(&config).is_empty());
    assert_eq!(theirs(), (before.1, 0));
    assert_eq!(on_its_way(&config), 0);
}

#[test]
fn what_was_moved_and_never_compared_goes_back_after_a_crash() {
    let (_temp, config, modules) = node_modules();
    let removals = state::removals(&config);
    let crash = |number: u8| {
        let stem = removals.join(format!("1-{number}"));
        let origin = modules.join("pkg");
        std::os::unix::fs::symlink(&origin, stem.with_extension("from")).unwrap();
        fs::rename(&origin, stem.with_extension("held")).unwrap();
    };
    crash(0);
    assert!(left_over(&config).is_empty());
    assert_eq!((files(&modules), on_its_way(&config)), (4, 0));
    assert_eq!(fs::read_dir(&removals).unwrap().count(), 0);
    // Something else is there by now. Both stay, and it says where.
    crash(1);
    fs::create_dir(modules.join("pkg")).unwrap();
    fs::write(modules.join("pkg/new.js"), "new").unwrap();
    for _ in 0..2 {
        let left = left_over(&config);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].waits_for, WaitsFor::Place);
        assert!(left[0].at.join("a.js").exists());
        assert_eq!(left[0].path, Some(modules.join("pkg")));
        manual(&config, &idle);
    }
    assert_eq!((files(&modules), on_its_way(&config)), (1, 4));
}

#[test]
fn an_owner_scoped_cleanup_touches_only_the_named_owners_caches() {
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

    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    assert!(snapshot.candidates.iter().all(|c| c.eligible));
    let only = |owners: &[PathBuf]| {
        let holder = Owner::assumed(&config);
        let cleanup = Cleanup {
            owners: Owners::Only(owners),
            activity: &idle,
            available: &plenty,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(&config.policy, &snapshot, Trigger::Manual, &cancel, 30, at);
        run.unwrap()
    };
    // Work alone: Projects' selected cache stays as it was.
    let run = only(&owner("Work"));
    assert_eq!((run.removed, run.skipped), (4, 0), "{:?}", run.details);
    assert_eq!((files(&work), files(&projects)), (0, 4));
    let run = only(&owner("Projects"));
    assert_eq!((run.removed, run.skipped), (4, 0), "{:?}", run.details);
    assert_eq!(files(&projects), 0);
}

#[test]
fn a_cargo_profile_that_was_stopped_keeps_its_locks_and_is_no_candidate_without_units() {
    let (_temp, config, profile) = checked_profile();
    // Stopped once build/ is gone.
    let expired = |_| !profile.join("build").exists();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    let stopped = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
    assert_eq!(stopped.partial, vec![profile.clone()], "{stopped:?}");
    assert!(profile.join("examples").is_dir());
    for name in [".cargo-build-lock", ".cargo-lock"] {
        assert!(profile.join(name).is_file(), "{name}");
    }
    assert!(measured(&config, at, &idle).candidates.is_empty());
    // A lock set alone is never a candidate.
    let candidate = Candidate::of(&profile, "", Kind::Cargo);
    assert!(!caches::recognized(&config, &candidate));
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
    let (off, on) = (attended_only(&config.policy), config.policy.clone());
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
        let holder = Owner::assumed(&config);
        let cleanup = Cleanup {
            holder: &holder,
            owners: Owners::All,
            activity: &idle,
            expired: &expired,
            available: &plenty,
            proc: Path::new("/proc"),
            slice: crate::clean::SLICE,
            pause: &|| (),
        };
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let run = cleanup.run(&off, &snapshot, trigger, &cancel, u64::MAX, at);
        let run = run.unwrap();
        assert_eq!(run.trigger, trigger);
        assert_eq!(
            deadline.get().is_none(),
            trigger.unattended(),
            "{trigger:?}"
        );
        let run = cleanup.run(&on, &snapshot, trigger, &cancel, u64::MAX, at);
        assert!(run.unwrap().timed_out, "{trigger:?}");
        // From when it began, which is somewhere in between, however busy the computer is.
        let begun = deadline.get().unwrap() - Duration::from_secs(seconds);
        assert!((started..=Instant::now()).contains(&begun), "{trigger:?}");
        assert_eq!(files(&modules), 4);
    }
}

#[test]
fn a_removal_stopped_at_any_file_leaves_no_fingerprint_without_its_output() {
    for legacy in [true, false] {
        let (_temp, _, profile) = build_script_profile(legacy);
        let files = tree_files(&profile).len();
        let mut stopped_at = std::collections::BTreeSet::new();
        // At every time that it asks, until it is not stopped any more.
        for checks in 1.. {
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
            if !run.cancelled {
                break;
            }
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
            stopped_at.is_superset(&(0..=files - locks).collect()),
            "{stopped_at:?}"
        );
    }
}
