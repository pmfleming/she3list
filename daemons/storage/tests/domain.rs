use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use storage_daemon::{clean, model::*, scan, state};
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
        // Shutdown cleanup is opt-in; these fixtures exercise it armed.
        policy: Policy {
            shutdown_enabled: true,
            ..Default::default()
        },
    };
    (
        Fixture {
            _temp: temp,
            _guard: guard,
        },
        config,
    )
}
fn profile(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name).join("debug");
    fs::create_dir_all(path.join("deps")).unwrap();
    fs::write(path.join(".cargo-lock"), "").unwrap();
    fs::write(path.join("deps/artifact"), vec![1u8; 8192]).unwrap();
    path
}
fn preview(config: &Config) -> Snapshot {
    let mut s = scan::scan(config, &config.policy, &AtomicBool::new(false)).unwrap();
    plan(&mut s, &config.policy, now() + 31 * DAY);
    s
}
fn execute(config: &Config, s: &Snapshot) -> Run {
    clean::clean(
        config,
        &config.policy,
        s,
        "manual",
        &AtomicBool::new(false),
        30,
        now() + 31 * DAY,
    )
    .unwrap()
}
#[test]
fn custom_profiles_are_discovered_and_cleaned_but_source_and_lock_remain() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/quality-stage-2-build");
    let source = c.workspace_roots[0].join("project/Cargo.toml");
    fs::write(&source, "source").unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 1);
    assert!(s.candidates[0].eligible);
    let r = execute(&c, &s);
    assert_eq!(r.removed, 1);
    assert!(r.reclaimed >= 8192);
    assert!(source.exists());
    assert!(p.join(".cargo-lock").exists());
    let history: Vec<Run> = state::load(&state::directory(&c).join("history.json"))
        .unwrap()
        .unwrap();
    assert_eq!(history[0].removed, 1);
}
#[test]
fn readonly_cargo_lock_data_does_not_block_artifact_cleanup() {
    use std::os::unix::fs::PermissionsExt;
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let lock_data = p.join("deps/Cargo.lock");
    fs::write(&lock_data, "immutable lock data").unwrap();
    fs::set_permissions(&lock_data, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(p.join(".cargo-lock"), fs::Permissions::from_mode(0o444)).unwrap();
    let run = execute(&c, &preview(&c));
    assert_eq!(run.removed, 1);
    assert_eq!(run.skipped, 0);
    assert_eq!(
        fs::read_to_string(lock_data).unwrap(),
        "immutable lock data"
    );
    assert!(p.join(".cargo-lock").exists());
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
    assert_eq!(
        s.candidates
            .iter()
            .filter(|p| p.kind == "cargo-aux")
            .count(),
        2
    );
    let run = execute(&c, &s);
    assert_eq!(run.removed, 3);
    assert_eq!(run.skipped, 0);
}

#[test]
fn cargo_registry_data_uses_native_locks_and_preserves_index_checkouts() {
    let (_temp, c) = fixture();
    fs::create_dir_all(c.home.join(".cargo/registry/cache/index")).unwrap();
    fs::create_dir_all(c.home.join(".cargo/registry/src/index/crate-1")).unwrap();
    fs::create_dir_all(c.home.join(".cargo/registry/index/checkout/.git")).unwrap();
    for file in [".package-cache", ".package-cache-mutate"] {
        fs::write(c.home.join(".cargo").join(file), "").unwrap();
    }
    fs::write(
        c.home.join(".cargo/registry/cache/index/crate-1.crate"),
        "archive",
    )
    .unwrap();
    fs::write(
        c.home.join(".cargo/registry/src/index/crate-1/Cargo.toml"),
        "downloaded manifest",
    )
    .unwrap();
    fs::write(
        c.home.join(".cargo/registry/src/index/crate-1/lib.rs"),
        "downloaded source",
    )
    .unwrap();
    let index = c.home.join(".cargo/registry/index/checkout/.git/HEAD");
    fs::write(&index, "index source").unwrap();
    let lock = fs::File::open(c.home.join(".cargo/.package-cache-mutate")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockShared).unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates.len(), 2);
    assert!(s.candidates.iter().all(|p| p.activity_blocked));
    drop(lock);
    let run = clean::clean(
        &c,
        &c.policy,
        &s,
        "shutdown",
        &AtomicBool::new(false),
        30,
        now() + 31 * DAY,
    )
    .unwrap();
    assert_eq!(run.removed, 3);
    assert!(index.exists());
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
    assert!(
        s.candidates
            .iter()
            .any(|p| p.kind == "node-modules" && !p.protected)
    );
    assert!(
        s.candidates
            .iter()
            .any(|p| p.kind == "playwright" && !p.protected)
    );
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
    assert_eq!(usage[0].category, "quality-run evidence (preserved)");
    assert!(usage[0].bytes >= fs::metadata(&report).unwrap().blocks() * 512);
    assert_eq!(execute(&c, &s).removed, 0);
    assert!(report.exists());
}
#[test]
fn active_cargo_lock_is_preserved_even_when_acquired_after_preview() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let s = preview(&c);
    let lock = fs::File::open(p.join(".cargo-lock")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let r = execute(&c, &s);
    assert_eq!(r.removed, 0);
    assert_eq!(r.skipped, 1);
    assert!(p.join("deps/artifact").exists());
    assert!(
        scan::scan(&c, &c.policy, &AtomicBool::new(false))
            .unwrap()
            .candidates[0]
            .activity_blocked
    );
}
#[test]
fn shutdown_rechecks_activity_without_expanding_a_manual_preview() {
    let (_temp, c) = fixture();
    let p = profile(&c.workspace_roots[0], "project/target");
    let lock = fs::File::open(p.join(".cargo-lock")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let s = preview(&c);
    assert!(s.candidates[0].activity_blocked);
    assert!(!s.candidates[0].eligible);
    let shutdown = |snapshot: &Snapshot| {
        clean::clean(
            &c,
            &c.policy,
            snapshot,
            "shutdown",
            &AtomicBool::new(false),
            30,
            now() + 31 * DAY,
        )
        .unwrap()
    };
    assert_eq!(shutdown(&s).removed, 0);
    drop(lock);
    assert_eq!(execute(&c, &s).removed, 0);
    let mut structurally_protected = s.clone();
    structurally_protected.candidates[0].protected = true;
    structurally_protected.candidates[0].reason =
        "Tracked source or unavailable Git inventory".into();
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
    assert!(
        std::process::Command::new("git")
            .arg("init")
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    let p = profile(&repo, "target");
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["add", "target/debug/deps/artifact"])
            .status()
            .unwrap()
            .success()
    );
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
    assert_eq!(s.candidates[0].kind, "cargo-shared");
    let bytes = fs::metadata(p.join("deps/artifact")).unwrap().blocks() * 512;
    assert!(s.candidates[0].bytes < 2 * bytes + 12288);
    let run = execute(&c, &s);
    assert_eq!(run.removed, 2);
    assert_eq!(run.reclaimed, bytes);
}
#[test]
fn warm_and_pinned_data_survive_and_small_profiles_obey_one_budget() {
    let (_temp, mut c) = fixture();
    profile(&c.workspace_roots[0], "a/target");
    profile(&c.workspace_roots[0], "b/target");
    let mut s = scan::scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
    assert!(s.candidates.iter().all(|c| !c.eligible));
    c.policy.excluded_projects = vec![c.home.join("Projects/../elsewhere")];
    assert!(c.policy.validate().is_err());
    c.policy.project_budget_gib = 1;
    for candidate in &mut s.candidates {
        candidate.bytes = GIB * 3 / 4;
    }
    plan(&mut s, &c.policy, now() + 2 * DAY);
    assert_eq!(s.candidates.iter().filter(|c| c.eligible).count(), 1);
    c.policy.excluded_projects = vec![c.workspace_roots[0].clone()];
    plan(&mut s, &c.policy, now() + 31 * DAY);
    assert!(s.candidates.iter().all(|c| !c.eligible));
}
#[test]
fn cancellations_locks_and_shutdown_opt_out_produce_no_deletions() {
    let (_temp, mut c) = fixture();
    let p = profile(&c.workspace_roots[0], "target");
    let s = preview(&c);
    let r = clean::clean(
        &c,
        &c.policy,
        &s,
        "manual",
        &AtomicBool::new(true),
        30,
        now() + 31 * DAY,
    )
    .unwrap();
    assert!(r.cancelled);
    assert_eq!(r.removed, 0);
    assert!(!r.timed_out, "an explicit cancellation is not a time limit");
    let lock = state::lock(&c).unwrap();
    assert!(
        clean::clean(
            &c,
            &c.policy,
            &s,
            "manual",
            &AtomicBool::new(false),
            30,
            now() + 31 * DAY
        )
        .is_err()
    );
    drop(lock);
    c.policy.shutdown_enabled = false;
    let r = clean::clean(
        &c,
        &c.policy,
        &s,
        "shutdown",
        &AtomicBool::new(false),
        30,
        now() + 31 * DAY,
    )
    .unwrap();
    assert_eq!(r.removed, 0);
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
    fs::write(
        logs.join(".storage-completed.json"),
        format!("{{\"schema_version\":1,\"completed_at\":{}}}", now()),
    )
    .unwrap();
    let s = preview(&c);
    assert_eq!(s.candidates[0].kind, "logs");
    assert!(s.candidates[0].eligible);
    assert_eq!(execute(&c, &s).removed, 1);
    assert!(logs.join(".storage-completed.json").exists());
    assert!(logs.join(".storage.lock").exists());
    fs::write(logs.join("report.md"), "evidence").unwrap();
    assert!(preview(&c).candidates.is_empty());
}

#[test]
fn configuration_follows_nixos_etc_symlink() {
    let (_fixture, config) = fixture();
    let real = config.home.join("static-storage-daemon.json");
    fs::write(&real, serde_json::to_vec(&config).unwrap()).unwrap();
    let link = config.home.join("storage-daemon.json");
    symlink(&real, &link).unwrap();
    assert_eq!(state::load_config(&link).unwrap().home, config.home);
    // Private state keeps its no-follow reader.
    assert!(state::load::<Config>(&link).is_err());
}
#[test]
fn shutdown_outcomes_are_distinguishable_and_idle_runs_do_not_flood_history() {
    let (_temp, c) = fixture();
    let history = || {
        state::load::<Vec<Run>>(&state::directory(&c).join("history.json"))
            .unwrap()
            .unwrap_or_default()
    };
    // No inventory: nothing runs and nothing is recorded.
    assert!(clean::shutdown(&c, 30).unwrap().is_none());
    assert!(history().is_empty());
    // Nothing eligible: repeated shutdowns keep a single row.
    let p = profile(&c.workspace_roots[0], "target");
    let fresh = scan::scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
    assert!(!fresh.candidates[0].eligible);
    let path = state::directory(&c).join("snapshot.json");
    state::save(&path, &fresh).unwrap();
    for _ in 0..3 {
        assert_eq!(clean::shutdown(&c, 30).unwrap().unwrap().removed, 0);
    }
    assert_eq!(history().len(), 1);
    // An exhausted budget is a time limit, not a cancellation.
    let mut aged = fresh.clone();
    aged.candidates[0].newest = 1;
    state::save(&path, &aged).unwrap();
    let run = clean::shutdown(&c, 0).unwrap().unwrap();
    assert!(run.cancelled && run.timed_out);
    assert!(p.join("deps/artifact").exists());
    assert_eq!(history().len(), 2);
    // An attempt that cannot run is recorded and deletes nothing.
    fs::write(&path, "not json").unwrap();
    assert!(clean::shutdown(&c, 30).is_err());
    let recorded = history();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].trigger, "shutdown");
    assert!(!recorded[0].error.is_empty());
    assert!(p.join("deps/artifact").exists());
    state::save(&path, &aged).unwrap();
    let run = clean::shutdown(&c, 30).unwrap().unwrap();
    assert_eq!(run.removed, 1);
    assert!(!run.timed_out && run.error.is_empty());
    assert!(!p.join("deps/artifact").exists());
}

#[test]
fn shutdown_cleanup_is_opt_in_and_a_policy_without_the_field_keeps_it_off() {
    assert!(!Policy::default().shutdown_enabled);
    let (_temp, mut c) = fixture();
    c.policy = Policy::default();
    let p = profile(&c.workspace_roots[0], "target");
    let mut aged = scan::scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
    aged.candidates[0].newest = 1;
    let directory = state::directory(&c);
    state::save(&directory.join("snapshot.json"), &aged).unwrap();
    // No policy saved (a fresh machine): nothing is deleted at shutdown.
    assert!(clean::shutdown(&c, 30).unwrap().is_none());
    assert!(p.join("deps/artifact").exists());
    // A policy written without the field means no opt-in, not the old default.
    fs::write(
        directory.join("policy.json"),
        r#"{"project_budget_gib":32}"#,
    )
    .unwrap();
    let policy = state::policy(&c, state::Access::Locked);
    assert_eq!(policy.project_budget_gib, 32);
    assert!(!policy.shutdown_enabled);
    assert!(clean::shutdown(&c, 30).unwrap().is_none());
    assert!(p.join("deps/artifact").exists());
    // An explicit opt-in still runs.
    state::save(
        &directory.join("policy.json"),
        &Policy {
            shutdown_enabled: true,
            ..Policy::default()
        },
    )
    .unwrap();
    assert_eq!(clean::shutdown(&c, 30).unwrap().unwrap().removed, 1);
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
    let newest = || {
        scan::scan(&c, &c.policy, &AtomicBool::new(false))
            .unwrap()
            .candidates[0]
            .newest
    };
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
    if after.atime() != before.atime() {
        eprintln!(
            "atime moved on read: {} -> {}",
            before.atime(),
            after.atime()
        );
    }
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
    let history: Vec<Run> = state::load(&directory.join("history.json"))
        .unwrap()
        .unwrap();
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
