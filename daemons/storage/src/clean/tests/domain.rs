use crate::{
    clean::{self, Cleanup},
    model::{
        Category, Config, DAY, GIB, Held, Kind, Policy, Reason, Run, Snapshot, Trigger, now, plan,
    },
    scan,
    state::{Kept, Owner, made as state},
};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tempfile::TempDir;
// Git child processes briefly inherit CLOEXEC descriptors before exec. Keep
// independent fixtures from inheriting each other's deliberate lock handles;
// contention itself is tested with separate open-file descriptions below.
static FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());
struct Fixture {
    _temp: TempDir,
    _guard: std::sync::MutexGuard<'static, ()>,
}
fn fixture() -> (Fixture, Config) {
    let guard = FIXTURE.lock().unwrap_or_else(|error| error.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    fs::create_dir(home.join("Projects")).unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        agent_scratch: None,
        state_directory: None,
        // Shutdown cleanup is opt-in; these fixtures exercise it armed.
        policy: Policy {
            shutdown_enabled: true,
            ..Default::default()
        },
    };
    let fixture = Fixture {
        _temp: temp,
        _guard: guard,
    };
    (fixture, config)
}
fn profile(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name).join("debug");
    fs::create_dir_all(path.join("deps")).unwrap();
    fs::write(path.join(".cargo-lock"), "").unwrap();
    fs::write(path.join("deps/artifact"), vec![1u8; 8192]).unwrap();
    path
}
fn lock(path: &Path) -> fs::File {
    let file = fs::File::open(path).unwrap();
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    file
}
fn measure(config: &Config) -> Snapshot {
    scan::scan(config, &config.policy, &AtomicBool::new(false)).unwrap()
}
fn preview(config: &Config) -> Snapshot {
    let mut s = measure(config);
    plan(
        &mut s,
        &config.policy,
        now() + 31 * DAY,
        Trigger::Manual,
        u64::MAX,
    );
    s
}
fn clean_as(config: &Config, s: &Snapshot, trigger: Trigger, cancel: bool) -> anyhow::Result<Run> {
    let cancel = AtomicBool::new(cancel);
    let at = now() + 31 * DAY;
    clean_at(config, s, trigger, &cancel, at)
}
fn clean_at(
    config: &Config,
    s: &Snapshot,
    trigger: Trigger,
    cancel: &AtomicBool,
    at: u64,
) -> anyhow::Result<Run> {
    let holder = Owner::assumed(config);
    Cleanup::live(&holder).run(&config.policy, s, trigger, cancel, 30, at)
}
fn shutdown(config: &Config, limit: u64, at: u64) -> anyhow::Result<Option<Run>> {
    clean::shutdown(&Owner::assumed(config), limit, at)
}
fn execute(config: &Config, s: &Snapshot) -> Run {
    clean_as(config, s, Trigger::Manual, false).unwrap()
}
fn history(config: &Config) -> Vec<Run> {
    state::load(config, Kept::History).unwrap_or_default()
}
#[test]
fn custom_profiles_are_cleaned_but_source_locks_and_lock_data_remain() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/quality-stage-2-build");
    let source = c.workspace_roots[0].join("project/Cargo.toml");
    fs::write(&source, "source").unwrap();
    let lock_data = p.join("deps/Cargo.lock");
    fs::write(&lock_data, "immutable lock data").unwrap();
    fs::set_permissions(&lock_data, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(p.join(".cargo-lock"), fs::Permissions::from_mode(0o444)).unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 1);
    assert!(s.candidates[0].eligible);
    let r = execute(&c, &s);
    assert_eq!((r.removed, r.skipped), (1, 0), "{:?}", r.details);
    assert!(r.reclaimed >= 8192);
    assert!(source.exists());
    assert!(p.join(".cargo-lock").exists());
    assert_eq!(
        fs::read_to_string(lock_data).unwrap(),
        "immutable lock data"
    );
    assert_eq!(history(&c)[0].removed, 1);
}

#[test]
fn custom_named_profiles_and_cargo_auxiliary_outputs_are_reclaimable() {
    let (_temp, c) = fixture();
    let debug = profile(&c.workspace_roots[0], "project/target");
    let target = debug.parent().unwrap();
    fs::rename(&debug, target.join("profiling")).unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    for name in ["doc", "criterion"] {
        fs::create_dir(target.join(name)).unwrap();
        fs::write(target.join(name).join("output.json"), "generated").unwrap();
    }
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 3);
    let auxiliary = s.candidates.iter().filter(|p| p.kind == Kind::CargoAux);
    assert_eq!(auxiliary.count(), 2);
    let run = execute(&c, &s);
    assert_eq!((run.removed, run.skipped), (3, 0));
}

#[test]
fn cargo_registry_data_uses_native_locks_and_preserves_index_checkouts() {
    let (_temp, c) = fixture();
    let registry = c.home.join(".cargo/registry");
    for dir in ["cache/index", "src/index/crate-1", "index/checkout/.git"] {
        fs::create_dir_all(registry.join(dir)).unwrap();
    }
    for (file, contents) in [
        ("../.package-cache", ""),
        ("../.package-cache-mutate", ""),
        ("cache/index/crate-1.crate", "archive"),
        ("src/index/crate-1/Cargo.toml", "downloaded manifest"),
        ("src/index/crate-1/lib.rs", "downloaded source"),
        ("index/checkout/.git/HEAD", "index source"),
    ] {
        fs::write(registry.join(file), contents).unwrap();
    }
    let lock = fs::File::open(c.home.join(".cargo/.package-cache-mutate")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockShared).unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 2);
    assert!(s.candidates.iter().all(|p| p.activity_blocked));
    crate::caches::let_go(lock);
    assert_eq!(
        clean_as(&c, &s, Trigger::Shutdown, false).unwrap().removed,
        3
    );
    assert!(registry.join("index/checkout/.git/HEAD").exists());
}

#[test]
fn dependency_and_browser_downloads_are_recognized_without_following_links() {
    let (_temp, c) = fixture();
    let project = c.workspace_roots[0].join("web");
    let dependencies = project.join("node_modules/pkg");
    fs::create_dir_all(&dependencies).unwrap();
    fs::write(project.join("package.json"), "{}").unwrap();
    fs::write(project.join("package-lock.json"), "{}").unwrap();
    fs::write(dependencies.join("package.json"), "{}").unwrap();
    let source = project.join("source.js");
    fs::write(&source, "user source").unwrap();
    symlink(&source, dependencies.join("linked-source")).unwrap();
    for name in ["chromium-123", ".links"] {
        let path = c.home.join(".cache/ms-playwright").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("data"), "cache").unwrap();
    }
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 2);
    for kind in [Kind::NodeModules, Kind::Playwright] {
        assert!(
            s.candidates.iter().any(|p| p.kind == kind && !p.protected),
            "{kind:?}"
        );
    }
    assert!(source.exists());
}

#[test]
fn quality_run_evidence_is_measured_separately_and_preserved() {
    let (_temp, c) = fixture();
    let evidence = c.workspace_roots[0].join("project/target/quality-runs");
    fs::create_dir_all(evidence.join("review/artifacts")).unwrap();
    let report = evidence.join("review/artifacts/report.json");
    fs::write(&report, "historical report").unwrap();
    fs::write(evidence.join("review/source.patch"), "source evidence").unwrap();
    let s = preview(&c);
    assert!(s.candidates.is_empty());
    let usage: Vec<_> = s.usage.iter().filter(|u| u.path == evidence).collect();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].category, Category::QualityRuns);
    assert!(usage[0].bytes >= fs::metadata(&report).unwrap().blocks() * 512);
    assert_eq!(execute(&c, &s).removed, 0);
    assert!(report.exists());
}
#[test]
fn active_cargo_lock_is_preserved_even_when_acquired_after_preview() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let s = preview(&c);
    let _lock = lock(&p.join(".cargo-lock"));
    let r = execute(&c, &s);
    assert_eq!((r.removed, r.skipped), (0, 1));
    assert!(p.join("deps/artifact").exists());
    assert!(measure(&c).candidates[0].activity_blocked);
}
#[test]
fn shutdown_rechecks_activity_without_expanding_a_manual_preview() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let lock = lock(&p.join(".cargo-lock"));
    let s = preview(&c);
    assert!(s.candidates[0].activity_blocked);
    assert!(!s.candidates[0].eligible);
    let shutdown = |snapshot: &Snapshot| clean_as(&c, snapshot, Trigger::Shutdown, false).unwrap();
    assert_eq!(shutdown(&s).removed, 0);
    crate::caches::let_go(lock);
    assert_eq!(execute(&c, &s).removed, 0);
    let mut structurally_protected = s.clone();
    structurally_protected.candidates[0].protected = true;
    structurally_protected.candidates[0].reason = Reason::Held(Held::TrackedSource);
    assert_eq!(shutdown(&structurally_protected).removed, 0);
    assert_eq!(shutdown(&s).removed, 1);
    assert!(!p.join("deps/artifact").exists());
}
#[test]
fn changed_tree_and_symlink_replacement_are_refused() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let s = preview(&c);
    fs::write(p.join("deps/new"), "new data").unwrap();
    assert_eq!(execute(&c, &s).removed, 0);
    let moved = p.with_file_name("saved");
    fs::rename(&p, &moved).unwrap();
    symlink(&moved, &p).unwrap();
    assert_eq!(execute(&c, &s).removed, 0);
    assert!(moved.join("deps/artifact").exists());
}
#[test]
fn source_manifests_nested_worktrees_and_git_tracked_files_are_protected() {
    let (_temp, c) = fixture();
    let root = &c.workspace_roots[0];
    for marker in ["Cargo.toml", ".git"] {
        let p = profile(root, marker);
        fs::write(p.join(marker), "source").unwrap();
    }
    let repo = root.join("tracked");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "git {args:?}");
    };
    git(&["init"]);
    let p = profile(&repo, "target");
    git(&["add", "target/debug/deps/artifact"]);
    let s = preview(&c);
    assert!(s.candidates.iter().all(|c| c.protected && !c.eligible));
    assert_eq!(execute(&c, &s).removed, 0);
    assert!(p.join("deps/artifact").exists());
}
#[test]
fn empty_home_git_does_not_disable_cache_measurement_and_hardlinks_are_counted_once() {
    let (_temp, c) = fixture();
    fs::create_dir(c.home.join(".git")).unwrap();
    let p = profile(&c.home.join(".cache/rqlens/helpers"), "helper/target");
    fs::hard_link(p.join("deps/artifact"), p.join("deps/alias")).unwrap();
    let s = preview(&c);
    assert!(!s.candidates[0].protected);
    assert!(s.candidates[0].eligible);
    assert_eq!(s.candidates[0].kind, Kind::CargoShared);
    let bytes = fs::metadata(p.join("deps/artifact")).unwrap().blocks() * 512;
    assert!(s.candidates[0].bytes < 2 * bytes + 12288);
    let run = execute(&c, &s);
    assert_eq!((run.removed, run.reclaimed), (2, bytes));
}
#[test]
fn warm_and_pinned_data_survive_and_small_profiles_obey_one_budget() {
    let (_temp, mut c) = fixture();
    profile(&c.workspace_roots[0], "a/target");
    profile(&c.workspace_roots[0], "b/target");
    let mut s = measure(&c);
    assert!(s.candidates.iter().all(|c| !c.eligible));
    c.policy.excluded_projects = vec![c.home.join("Projects/../elsewhere")];
    assert!(c.policy.check::<()>().is_err());
    c.policy.project_budget_gib = 1;
    for candidate in &mut s.candidates {
        candidate.bytes = GIB * 3 / 4;
    }
    plan(
        &mut s,
        &c.policy,
        now() + 2 * DAY,
        Trigger::Manual,
        u64::MAX,
    );
    let eligible = || s.candidates.iter().filter(|c| c.eligible).count();
    assert_eq!(eligible(), 1);
    c.policy.excluded_projects = vec![c.workspace_roots[0].clone()];
    plan(
        &mut s,
        &c.policy,
        now() + 31 * DAY,
        Trigger::Manual,
        u64::MAX,
    );
    assert!(s.candidates.iter().all(|c| !c.eligible));
}
#[test]
fn cancellations_and_shutdown_opt_out_produce_no_deletions() {
    let (_temp, mut c) = fixture();
    let p = profile(&c.workspace_roots[0], "target");
    let s = preview(&c);
    let r = clean_as(&c, &s, Trigger::Manual, true).unwrap();
    assert!(r.cancelled);
    assert_eq!(r.removed, 0);
    assert!(!r.timed_out, "an explicit cancellation is not a time limit");
    c.policy.shutdown_enabled = false;
    assert_eq!(
        clean_as(&c, &s, Trigger::Shutdown, false).unwrap().removed,
        0
    );
    assert!(p.join("deps/artifact").exists());
}
#[test]
fn nested_and_duplicate_workspace_roots_do_not_duplicate_candidates() {
    let (_temp, mut c) = fixture();
    profile(&c.workspace_roots[0], "p/target");
    c.workspace_roots.push(c.workspace_roots[0].join("p"));
    c.workspace_roots.push(c.workspace_roots[0].clone());
    assert_eq!(preview(&c).candidates.len(), 1);
}

#[test]
fn only_explicitly_completed_log_batches_are_eligible() {
    let (_temp, c) = fixture();
    let logs = c.workspace_roots[0].join("run/logs");
    fs::create_dir_all(&logs).unwrap();
    fs::write(logs.join("build.log"), "log data").unwrap();
    assert!(preview(&c).candidates.is_empty());
    fs::write(logs.join(".storage.lock"), "").unwrap();
    let completion = logs.join(".storage-completed");
    for (completed_at, recognized) in [(0, false), (now() + DAY, false), (now(), true)] {
        let marker = format!("1\n{completed_at}\n");
        fs::write(&completion, marker).unwrap();
        assert_eq!(
            !preview(&c).candidates.is_empty(),
            recognized,
            "{completed_at}"
        );
    }
    // Not without the lock as a plain file, and not beside a marker that was being written.
    let (lock, away) = (logs.join(".storage.lock"), c.home.join("away"));
    let new = logs.join(".storage-completed.new");
    fs::rename(&lock, &away).unwrap();
    assert!(preview(&c).candidates.is_empty());
    symlink(&away, &lock).unwrap();
    assert!(preview(&c).candidates.is_empty());
    fs::rename(&away, &lock).unwrap();
    fs::write(&new, "1\n").unwrap();
    assert!(preview(&c).candidates.is_empty());
    fs::remove_file(new).unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates[0].kind, Kind::Logs);
    assert!(s.candidates[0].eligible);
    assert_eq!(execute(&c, &s).removed, 1);
    assert!(completion.exists());
    assert!(logs.join(".storage.lock").exists());
    fs::write(logs.join("report.md"), "evidence").unwrap();
    assert!(preview(&c).candidates.is_empty());
}

// The daemon before this one asked for another file. Logs that have only that one, or both, stay,
// and the inventory says which they are.
#[test]
fn logs_that_are_complete_in_the_old_form_stay_and_are_named() {
    let (_temp, c) = fixture();
    let batch = |number: usize| c.workspace_roots[0].join(format!("run/{number:02}"));
    let old = |number| batch(number).join(".storage-completed.json");
    for number in 0..10 {
        fs::create_dir_all(batch(number)).unwrap();
        for file in ["build.log", ".storage.lock"] {
            fs::write(batch(number).join(file), "").unwrap();
        }
        let marker = format!("{{\"schema_version\":1,\"completed_at\":{}}}", now());
        fs::write(old(number), marker).unwrap();
    }
    let complete = |number| {
        let marker = format!("1\n{}\n", now());
        fs::write(batch(number).join(".storage-completed"), marker).unwrap();
    };
    // Nothing of this one would go with the new file either.
    fs::write(batch(9).join("report.md"), "evidence").unwrap();
    complete(0);
    // Nor is there anything left in one that the daemon before has cleaned, and what is in no
    // workspace is not for the daemon to clean.
    let cleaned = c.workspace_roots[0].join("run/cleaned");
    let outside = c.home.join(crate::caches::RQLENS_HELPERS).join("logs");
    for folder in [&cleaned, &outside] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(".storage.lock"), "").unwrap();
        fs::copy(old(0), folder.join(".storage-completed.json")).unwrap();
    }
    fs::write(outside.join("build.log"), "log data").unwrap();
    let note = |s: &Snapshot| match s.observation_notes.as_slice() {
        [] => None,
        [note] => Some(note.clone()),
        more => panic!("{more:?}"),
    };
    let s = preview(&c);
    assert!(s.complete && s.errors.is_empty() && s.candidates.is_empty());
    let said = note(&s).unwrap();
    let begins = "Completed logs that stay until .storage-completed takes the place of \
                  .storage-completed.json: ";
    let named = said.strip_prefix(begins).expect(&said);
    let first: Vec<_> = (0..8).map(|it| batch(it).display().to_string()).collect();
    assert_eq!(named, format!("{} and 1 more", first.join(", ")));
    // Whoever asks by hand reads it too.
    let state = storage_api::examples::state();
    let text = crate::report::text(&state, &s.inventory());
    assert!(text.contains(&said), "{text}");
    for number in 1..9 {
        complete(number);
        fs::remove_file(old(number)).unwrap();
    }
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 8);
    assert_eq!(note(&s), Some(format!("{begins}{}", batch(0).display())));
    fs::remove_file(old(0)).unwrap();
    let s = preview(&c);
    assert_eq!((s.candidates.len(), note(&s)), (9, None));
}

// A link is neither of the two files, wherever it leads, and nothing that has one is named.
#[test]
fn logs_with_a_link_in_the_place_of_a_completion_file_are_not_named() {
    let (_temp, c) = fixture();
    let logs = c.workspace_roots[0].join("run/logs");
    let (old, new) = (
        logs.join(".storage-completed.json"),
        logs.join(".storage-completed"),
    );
    let (away, nowhere) = (c.home.join("away"), c.home.join("nowhere"));
    fs::create_dir_all(&logs).unwrap();
    for file in ["build.log", ".storage.lock"] {
        fs::write(logs.join(file), "log data").unwrap();
    }
    fs::write(&old, "{\"schema_version\":1,\"completed_at\":1}").unwrap();
    let named = || preview(&c).observation_notes.len();
    assert_eq!(named(), 1);
    symlink(&nowhere, &new).unwrap();
    assert_eq!(named(), 0, "a new one that leads nowhere");
    fs::remove_file(&new).unwrap();
    fs::rename(&old, &away).unwrap();
    symlink(&away, &old).unwrap();
    assert_eq!(named(), 0, "an old one that leads to a good one");
    assert!(preview(&c).candidates.is_empty());
}

// Only what the new file in the place of the old one would complete is named as waiting for that.
#[test]
fn logs_are_named_as_waiting_only_where_the_new_completion_file_is_all_that_is_missing() {
    let old = |at| Some(format!("{{\"schema_version\":1,\"completed_at\":{at}}}"));
    let new = |at| Some(format!("1\n{at}\n"));
    let text = |it: &str| Some(it.to_owned());
    let (past, future) = (now() - DAY, now() + DAY);
    let cases = [
        ("old", old(past), None, true),
        ("both", old(past), new(past), true),
        ("only the new one is complete", text(""), new(past), true),
        ("an empty old one", text(""), None, false),
        ("no JSON", text("done"), None, false),
        (
            "another version",
            text("{\"schema_version\":2,\"completed_at\":1}"),
            None,
            false,
        ),
        (
            "something more",
            text("{\"schema_version\":1,\"completed_at\":1,\"x\":1}"),
            None,
            false,
        ),
        ("no time", old(0), None, false),
        ("a time to come", old(future), None, false),
        ("both, the new one empty", old(past), text(""), false),
        (
            "both, the new one in the old form",
            old(past),
            old(past),
            false,
        ),
        (
            "both, the new one of a time to come",
            old(past),
            new(future),
            false,
        ),
    ];
    // And never the workspace itself, which is not for the daemon to clean.
    let mut wrong = vec![];
    for inside in ["run/logs", ""] {
        for (case, old, new, waits) in &cases {
            let (_temp, c) = fixture();
            let logs = c.workspace_roots[0].join(inside);
            fs::create_dir_all(&logs).unwrap();
            for file in ["build.log", ".storage.lock"] {
                fs::write(logs.join(file), "log data").unwrap();
            }
            let (before, now) = (".storage-completed.json", ".storage-completed");
            for (file, content) in [(before, old), (now, new)] {
                if let Some(content) = content {
                    fs::write(logs.join(file), content).unwrap();
                }
            }
            let s = preview(&c);
            assert!(
                s.complete && s.errors.is_empty() && s.candidates.is_empty(),
                "{case}"
            );
            let waits = *waits && !inside.is_empty();
            if s.observation_notes.len() != usize::from(waits) {
                wrong.push(format!("{inside}: {case}"));
            }
            // What the note asks for is enough, and it is not enough where there is none.
            if inside.is_empty() || (new.is_none() && !waits) {
                continue;
            }
            if new.is_none() {
                fs::write(logs.join(now), format!("1\n{past}\n")).unwrap();
            }
            fs::remove_file(logs.join(before)).unwrap();
            let s = preview(&c);
            assert_eq!(s.candidates.len(), usize::from(waits), "{case}");
            assert!(s.observation_notes.is_empty(), "{case}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "Nix writes the configuration as JSON"
)]
fn configuration_follows_nixos_etc_symlink() {
    let (_fixture, config) = fixture();
    let real = config.home.join("static-storage-daemon.json");
    fs::write(&real, serde_json::to_vec(&config).unwrap()).unwrap();
    let link = config.home.join("storage-daemon.json");
    symlink(&real, &link).unwrap();
    assert_eq!(state::load_config(&link).unwrap().home, config.home);
}
#[test]
fn shutdown_outcomes_are_distinguishable_and_idle_runs_do_not_flood_history() {
    let (_temp, c) = fixture();
    // Only the owner's saved policy arms shutdown cleanup.
    state::save_policy(&c, &c.policy);
    // No inventory: nothing runs and nothing is recorded.
    assert!(shutdown(&c, 30, now()).unwrap().is_none());
    assert!(history(&c).is_empty());
    // Nothing eligible: repeated shutdowns keep a single row.
    let p = profile(&c.workspace_roots[0], "target");
    let fresh = measure(&c);
    assert!(!fresh.candidates[0].eligible);
    let path = state::file(&c, Kept::Snapshot);
    state::save(&c, Kept::Snapshot, &fresh);
    for _ in 0..3 {
        assert_eq!(shutdown(&c, 30, now()).unwrap().unwrap().removed, 0);
    }
    assert_eq!(history(&c).len(), 1);
    // An exhausted budget is a time limit, not a cancellation.
    let mut aged = fresh.clone();
    aged.candidates[0].newest = 1;
    state::save(&c, Kept::Snapshot, &aged);
    let run = shutdown(&c, 0, now()).unwrap().unwrap();
    assert!(run.cancelled && run.timed_out);
    assert!(p.join("deps/artifact").exists());
    assert_eq!(history(&c).len(), 2);
    // An attempt that cannot run is recorded and deletes nothing.
    fs::write(&path, "not json").unwrap();
    assert!(shutdown(&c, 30, now()).is_err());
    let recorded = history(&c);
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].trigger, Trigger::Shutdown);
    assert!(recorded[0].error.is_some());
    assert!(p.join("deps/artifact").exists());
    state::save(&c, Kept::Snapshot, &aged);
    let run = shutdown(&c, 30, now() + 31 * DAY).unwrap().unwrap();
    assert_eq!(run.removed, 1);
    assert!(!run.timed_out && run.error.is_none());
    assert!(!p.join("deps/artifact").exists());
}

#[test]
fn shutdown_cleanup_is_opt_in_and_a_policy_that_is_not_whole_keeps_it_off() {
    assert!(!Policy::default().shutdown_enabled);
    let (_temp, mut c) = fixture();
    c.policy = Policy::default();
    let p = profile(&c.workspace_roots[0], "target");
    let mut aged = measure(&c);
    aged.candidates[0].newest = 1;
    state::save(&c, Kept::Snapshot, &aged);
    // No policy saved (a fresh machine): nothing is deleted at shutdown.
    assert!(shutdown(&c, 30, now()).unwrap().is_none());
    assert!(p.join("deps/artifact").exists());
    // One that is not whole is none, whatever it switches on.
    let partly = r#"{"format":3,"is":{"generation":1,"policy":{"shutdown_enabled":true}}}"#;
    fs::write(state::file(&c, Kept::Policy), partly).unwrap();
    assert_eq!(state::policy(&c), Policy::default());
    assert!(shutdown(&c, 30, now() + 31 * DAY).unwrap().is_none());
    assert!(p.join("deps/artifact").exists());
    // An explicit opt-in still runs.
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    state::save_policy(&c, &armed);
    assert_eq!(
        shutdown(&c, 30, now() + 31 * DAY).unwrap().unwrap().removed,
        1
    );
    assert!(!p.join("deps/artifact").exists());
}

#[test]
fn last_use_counts_file_reads_but_reads_never_change_identity() {
    use std::{
        fs::{File, FileTimes},
        time::{Duration, SystemTime},
    };
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "target");
    let artifact = p.join("deps/artifact");
    let set_atime = |path: &Path, at: SystemTime| {
        File::open(path)
            .unwrap()
            .set_times(FileTimes::new().set_accessed(at))
            .unwrap();
    };
    let newest = || measure(&c).candidates[0].newest;
    // A file read (atime) is use: it holds the cache back like a write.
    let later = SystemTime::now() + Duration::from_secs(10 * DAY);
    set_atime(&artifact, later);
    assert!(newest() >= now() + 9 * DAY);
    // Directory atimes are not: listing them is what inventory itself does.
    set_atime(&artifact, SystemTime::UNIX_EPOCH + Duration::from_secs(1));
    set_atime(&p.join("deps"), later);
    assert!(newest() < now() + DAY);
    // A read after the scan moves atime (where the mount records it) without
    // touching ctime: the measured identity holds and cleanup proceeds.
    let before = fs::metadata(&artifact).unwrap();
    let s = preview(&c);
    assert_eq!(fs::read(&artifact).unwrap().len(), 8192);
    let after = fs::metadata(&artifact).unwrap();
    assert_eq!(
        (after.ctime(), after.ctime_nsec()),
        (before.ctime(), before.ctime_nsec())
    );
    assert_eq!(
        preview(&c).candidates[0].fingerprint,
        s.candidates[0].fingerprint
    );
    let run = execute(&c, &s);
    assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
}

#[test]
fn a_cleanup_that_deleted_is_recorded_even_when_history_was_unreadable() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "target");
    let directory = state::directory(&c);
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("history.json"), "{ not a history").unwrap();
    let run = execute(&c, &preview(&c));
    assert_eq!(run.removed, 1);
    assert!(!p.join("deps/artifact").exists());
    assert!(
        !run.details
            .iter()
            .any(|d| d.starts_with("History not saved"))
    );
    let history = history(&c);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, run.id);
    let kept: Vec<_> = fs::read_dir(&directory)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("history.json.unreadable-")
        })
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        fs::read_to_string(kept[0].path()).unwrap(),
        "{ not a history"
    );
}

// Cargo 1.100's combined build and artifact directory: three root locks, no
// deps/ or .fingerprint/, units in build/<pkg>/<16 hex>/, incremental sessions
// beside their own lock files, and a final binary hard-linked into its unit.
fn combined_profile(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name).join("debug");
    let unit = path.join("build/pkg/0123456789abcdef");
    let session = path.join("incremental/pkg-1abc/s-h0-x1");
    for dir in [&unit.join("fingerprint"), &unit.join("out"), &session] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::create_dir(path.join("examples")).unwrap();
    for name in [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"] {
        fs::write(path.join(name), "").unwrap();
    }
    fs::write(unit.join("fingerprint/lib-pkg"), "fingerprint").unwrap();
    fs::write(unit.join("out/pkg"), vec![1u8; 8192]).unwrap();
    fs::hard_link(unit.join("out/pkg"), path.join("pkg")).unwrap();
    fs::write(session.join("query-cache.bin"), "session").unwrap();
    fs::write(session.with_file_name("s-h0-x1.lock"), "").unwrap();
    path
}
#[test]
fn cargo_1_100_profiles_are_cleaned_down_to_their_root_locks() {
    let (_temp, c) = fixture();
    let p = combined_profile(&c.workspace_roots[0], "project/target");
    let target = p.parent().unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    fs::create_dir(target.join("doc")).unwrap();
    fs::write(target.join("doc/.lock"), "").unwrap();
    fs::write(target.join("doc/index.html"), "generated").unwrap();
    let lock_data = p.join("build/pkg/0123456789abcdef/out/Cargo.lock");
    fs::write(&lock_data, "lock data").unwrap();
    let s = preview(&c);
    let mut kinds: Vec<_> = s.candidates.iter().map(|c| c.kind).collect();
    kinds.sort();
    assert_eq!(kinds, [Kind::Cargo, Kind::CargoAux]);
    assert!(s.candidates.iter().all(|c| c.eligible), "{s:?}");
    let run = execute(&c, &s);
    // Five unit, session and binary files, and the generated doc page.
    assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
    assert!(run.reclaimed >= 8192);
    for name in [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"] {
        assert!(p.join(name).is_file(), "{name}");
    }
    assert!(target.join("doc/.lock").is_file());
    assert!(!target.join("doc/index.html").exists());
    // rustc's session locks went with their sessions; nothing dead remains.
    assert!(!p.join("incremental").exists());
    assert!(!p.join("pkg").exists() && !p.join("examples").exists());
    assert_eq!(fs::read_to_string(lock_data).unwrap(), "lock data");
}
#[test]
fn only_a_full_cargo_lock_set_beside_units_or_sessions_is_a_profile() {
    let (_temp, c) = fixture();
    let root = &c.workspace_roots[0];
    // Check-only: no artifact lock, no incremental/, one unit.
    let checked = combined_profile(root, "checked");
    fs::remove_file(checked.join(".cargo-artifact-lock")).unwrap();
    fs::remove_dir_all(checked.join("incremental")).unwrap();
    // A split build.build-dir holds only the build lock: measured, not cleaned.
    let split = combined_profile(root, "split");
    fs::remove_file(split.join(".cargo-lock")).unwrap();
    // Both locks, but nothing Cargo would have made.
    let unrelated = combined_profile(root, "unrelated");
    fs::remove_dir_all(unrelated.join("incremental")).unwrap();
    fs::rename(
        unrelated.join("build/pkg/0123456789abcdef"),
        unrelated.join("build/pkg/not-a-unit"),
    )
    .unwrap();
    // A symlinked lock is never Cargo's.
    let linked = combined_profile(root, "linked");
    fs::remove_file(linked.join(".cargo-build-lock")).unwrap();
    symlink(linked.join(".cargo-lock"), linked.join(".cargo-build-lock")).unwrap();
    let s = preview(&c);
    let paths: Vec<_> = s.candidates.iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [checked]);
    let split_usage = s.usage.iter().find(|u| u.path == *root).unwrap();
    assert!(split_usage.bytes >= 3 * 8192);
}
#[test]
fn every_present_cargo_lock_blocks_removal_even_when_shared() {
    for name in [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"] {
        let (_temp, c) = fixture();
        let p = combined_profile(&c.workspace_roots[0], "target");
        let s = preview(&c);
        assert!(s.candidates[0].eligible, "{name}");
        let held = fs::File::open(p.join(name)).unwrap();
        rustix::fs::flock(&held, rustix::fs::FlockOperation::NonBlockingLockShared).unwrap();
        let run = execute(&c, &s);
        assert_eq!((run.removed, run.skipped), (0, 1), "{name}");
        assert!(p.join("pkg").exists(), "{name}");
        assert!(measure(&c).candidates[0].activity_blocked, "{name}");
        crate::caches::let_go(held);
        assert_eq!(execute(&c, &s).removed, 5, "{name}");
    }
}
#[test]
fn a_cache_used_since_the_scan_is_refused_by_its_fresh_last_use() {
    let (_temp, mut c) = fixture();
    let p = profile(&c.workspace_roots[0], "target");
    let clean = |c: &Config, s: &Snapshot, at: u64| {
        let cancel = AtomicBool::new(false);
        clean_at(c, s, Trigger::Shutdown, &cancel, at).unwrap()
    };
    let refused = |run: &Run| {
        (run.removed, run.skipped) == (0, 1)
            && run.details.iter().any(|d| d.contains("Used since scan"))
    };
    // The scan saw it unused for long; its last use is now. A read would do
    // the same without changing the fingerprint.
    let mut s = measure(&c);
    s.candidates[0].newest = 1;
    let run = clean(&c, &s, now());
    assert!(refused(&run), "warm: {run:?}");
    // Past the warm window, but retention chose it and it is inside again.
    let run = clean(&c, &s, now() + 2 * DAY);
    assert!(refused(&run), "retention: {run:?}");
    assert!(p.join("deps/artifact").exists());
    // The budget chose it: being past the warm window is enough.
    c.policy.project_budget_gib = 1;
    s.candidates[0].newest = now() - 3 * DAY;
    s.candidates[0].bytes = 2 * GIB;
    let run = clean(&c, &s, now() + 2 * DAY);
    assert_eq!((run.removed, run.skipped), (1, 0), "{run:?}");
    assert!(!p.join("deps/artifact").exists());
}
