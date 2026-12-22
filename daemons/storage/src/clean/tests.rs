use super::{Cleanup, Owners, ParentDirectory, Path, PathBuf, caches, state};
use crate::model::{Config, DAY, Policy, Run, Snapshot, Trigger, now, plan};
use crate::scan;
use rustix::fs::AtFlags;
use std::fs::{self, File};
use std::{
    cell::Cell,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
fn config(home: &Path) -> Config {
    Config {
        home: home.into(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        agent_scratch: None,
        state_directory: None,
        // Shutdown cleanup is opt-in; these fixtures exercise it armed.
        policy: Policy {
            shutdown_enabled: true,
            ..Default::default()
        },
    }
}
fn idle(_: &str) -> bool {
    false
}
// Free space far above any target: never pressure.
fn plenty(_: &Path) -> anyhow::Result<u64> {
    Ok(u64::MAX)
}
fn until_deadline(deadline: Instant) -> bool {
    Instant::now() >= deadline
}
fn measured(config: &Config, at: u64, activity: &dyn Fn(&str) -> bool) -> Snapshot {
    let cancel = AtomicBool::new(false);
    let mut snapshot = scan::scan_with_activity(
        config,
        &config.policy,
        &cancel,
        activity,
        Path::new("/proc"),
        (scan::Observation::Quick(None), now()),
    )
    .unwrap();
    plan(&mut snapshot, &config.policy, at, Trigger::Manual, u64::MAX);
    snapshot
}
// One cleanup under the operation lock, as clean_locked runs it.
fn run(
    config: &Config,
    snapshot: &Snapshot,
    trigger: Trigger,
    at: u64,
    activity: &dyn Fn(&str) -> bool,
    expired: &dyn Fn(Instant) -> bool,
) -> Run {
    let _operation = state::lock(config).unwrap();
    let cleanup = Cleanup {
        owners: Owners::All,
        config,
        activity,
        expired,
        available: &plenty,
        proc: Path::new("/proc"),
        slice: super::SLICE,
    };
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(&config.policy, snapshot, trigger, &cancel, 30, at);
    run.unwrap()
}
fn noted(run: &Run, prefix: &str) -> bool {
    run.details.iter().any(|d| d.contains(prefix))
}

#[test]
fn one_parent_handle_serves_many_files_and_replacements_are_refused() {
    let temporary = tempfile::tempdir().unwrap();
    let parent = temporary.path().canonicalize().unwrap().join("parent");
    fs::create_dir(&parent).unwrap();
    let expected = fs::metadata(&parent).unwrap();
    let mut cache = ParentDirectory::default();
    for i in 0..1000 {
        let name = i.to_string();
        fs::write(parent.join(&name), "artifact").unwrap();
        let fd = cache.get(&parent, &expected).unwrap();
        rustix::fs::unlinkat(fd, name.as_str(), AtFlags::empty()).unwrap();
    }
    assert_eq!(cache.opens, 1);
    // Opening a new parent always checks its measured identity.
    cache.current = None;
    fs::rename(&parent, parent.with_file_name("saved")).unwrap();
    fs::create_dir(&parent).unwrap();
    assert!(cache.get(&parent, &expected).is_err());
    fs::remove_dir(&parent).unwrap();
    std::os::unix::fs::symlink(parent.with_file_name("saved"), &parent).unwrap();
    assert!(cache.get(&parent, &expected).is_err());
    // Entries of a parent the tree never measured are refused.
    assert!(cache.entry(&parent.join("file")).is_err());
}

// A shared cache, or node_modules, with one data file and a fake /proc
// whose only process can be renamed into a cache writer.
fn shared_cache(suffix: &str) -> (tempfile::TempDir, Config, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let cache = home.join(suffix);
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("data"), "reproducible data").unwrap();
    let proc = home.join("proc");
    fs::create_dir_all(proc.join("123")).unwrap();
    fs::write(proc.join("123/cmdline"), b"pipewire\0").unwrap();
    (temp, config(&home), cache, proc)
}
#[test]
fn shared_caches_recheck_tools_at_deletion_and_shutdown_after_tools_exit() {
    use std::os::unix::fs::PermissionsExt;
    for (suffix, kind, writer) in [
        (".npm/_cacache/content-v2/sha512/ab", "node", "npm"),
        (".npm/_npx/job", "node", "node"),
        (
            ".gradle/caches/9.0",
            "gradle",
            "java\0org.gradle.launcher.daemon.bootstrap.GradleDaemon",
        ),
        (".cache/pip/http-v2", "python", "python3\0-m\0pip"),
        (".cache/bun/pkg", "node", "bun"),
        (".cache/.bun/install/cache/pkg", "node", "bun"),
        (".cache/ms-playwright/chromium-123", "playwright", "node"),
        ("Projects/web/node_modules", "node-modules", "node"),
    ] {
        let (_temp, config, cache, proc) = shared_cache(suffix);
        if kind == "node-modules" {
            for manifest in ["package.json", "package-lock.json"] {
                fs::write(cache.parent().unwrap().join(manifest), "{}").unwrap();
            }
        }
        let original = config.home.join("source.js");
        fs::write(&original, "source").unwrap();
        if matches!(kind, "node" | "node-modules" | "playwright") {
            std::os::unix::fs::symlink(&original, cache.join("external-link")).unwrap();
        }
        fs::write(cache.join("cache.lock"), "").unwrap();
        let manifest = cache.join("Cargo.lock");
        fs::write(&manifest, "immutable dependency manifest").unwrap();
        fs::set_permissions(&manifest, fs::Permissions::from_mode(0o444)).unwrap();
        let activity = |kind: &str| caches::active_in(kind, &proc);
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &activity);
        assert_eq!(preview.candidates.len(), 1, "{suffix}");
        assert!(preview.candidates[0].eligible, "{suffix}: {preview:?}");
        fs::write(proc.join("123/cmdline"), writer).unwrap();
        let blocked = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &activity,
            &until_deadline,
        );
        assert_eq!((blocked.removed, blocked.skipped), (0, 1), "{suffix}");
        let active_preview = measured(&config, at, &activity);
        assert!(active_preview.candidates[0].activity_blocked);
        assert!(!active_preview.candidates[0].eligible);
        fs::write(proc.join("123/cmdline"), "pipewire-pulse").unwrap();
        let run = run(
            &config,
            &active_preview,
            Trigger::Shutdown,
            at,
            &activity,
            &until_deadline,
        );
        assert!(run.removed >= 1, "{suffix}: {:?}", run.details);
        assert_eq!(run.skipped, 0, "{suffix}: {:?}", run.details);
        assert!(!cache.join("data").exists());
        assert!(cache.join("cache.lock").exists());
        assert_eq!(
            fs::read_to_string(manifest).unwrap(),
            "immutable dependency manifest"
        );
        assert_eq!(fs::read_to_string(original).unwrap(), "source");
    }
}
#[test]
fn native_shared_cache_locks_block_deletion_even_without_a_named_tool() {
    let (_temp, config, cache, proc) = shared_cache(".gradle/caches/9.0");
    let lock_path = cache.join("fileHashes.lock");
    fs::write(&lock_path, "").unwrap();
    let lock = File::open(&lock_path).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let activity = |kind: &str| caches::active_in(kind, &proc);
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &activity);
    let blocked = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &activity,
        &until_deadline,
    );
    assert_eq!(blocked.skipped, 1);
    assert!(cache.join("data").exists());
    drop(lock);
    let run = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &activity,
        &until_deadline,
    );
    assert_eq!(run.removed, 1);
    assert!(lock_path.exists());
}

#[test]
fn a_cache_with_thousands_of_lock_files_is_cleaned_within_the_units_descriptor_limit() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    // Cleanup holds every lock file open while removing. The units allow
    // 65,536 descriptors (nix/module.nix); a soft limit of 1,024 failed
    // every Gradle cleanup with EMFILE.
    let limit = getrlimit(Resource::Nofile);
    let units = Rlimit {
        current: Some(65_536.min(limit.maximum.unwrap_or(u64::MAX))),
        maximum: limit.maximum,
    };
    setrlimit(Resource::Nofile, units).unwrap();
    let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
    for i in 0..3700 {
        let directory = cache.join((i % 37).to_string());
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{i}.lock")), "").unwrap();
    }
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    let run = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
    assert!(!cache.join("data").exists());
    assert_eq!(files(&cache), 3700);
}
#[test]
fn cargo_registry_locks_are_probed_once_and_held_across_its_crates() {
    use rustix::fs::{FlockOperation, flock};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = config(&home);
    let cargo = home.join(".cargo");
    let sources = cargo.join("registry/src/index.crates.io-0");
    let crates = ["a-1.0.0", "b-2.0.0", "c-0.1.0"].map(|name| sources.join(name));
    for krate in &crates {
        fs::create_dir_all(krate.join("src")).unwrap();
        fs::write(krate.join("Cargo.toml"), "[package]").unwrap();
        fs::write(krate.join("src/lib.rs"), "pub fn f() {}").unwrap();
    }
    for lock in [".package-cache", ".package-cache-mutate"] {
        fs::write(cargo.join(lock), "").unwrap();
    }
    // A Cargo holds the package cache through the inventory and the first
    // cleanup: every crate is held back alike, and skipped in one note.
    let cache = File::open(cargo.join(".package-cache")).unwrap();
    flock(&cache, FlockOperation::NonBlockingLockExclusive).unwrap();
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    assert_eq!(preview.candidates.len(), 3);
    assert!(preview.candidates.iter().all(|c| c.activity_blocked));
    let skipped = run(
        &config,
        &preview,
        Trigger::Shutdown,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!(
        (skipped.removed, skipped.skipped),
        (0, 3),
        "{:?}",
        skipped.details
    );
    assert_eq!(skipped.details.len(), 1, "{:?}", skipped.details);
    assert!(skipped.details[0].starts_with("Cargo registry: 3 crates skipped"));
    // Free: taken once and held from the first crate to the last.
    drop(cache);
    let gone = || crates.iter().filter(|c| !c.join("src").exists()).count();
    let held = Cell::new(true);
    let expired = |_| {
        if (1..3).contains(&gone()) {
            let cache = File::open(cargo.join(".package-cache")).unwrap();
            let free = flock(&cache, FlockOperation::NonBlockingLockExclusive).is_ok();
            held.set(held.get() && !free);
        }
        false
    };
    let run = run(&config, &preview, Trigger::Shutdown, at, &idle, &expired);
    assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
    assert_eq!(gone(), 3);
    assert!(held.get());
    for lock in [".package-cache", ".package-cache-mutate"] {
        assert!(cargo.join(lock).is_file());
    }
}

#[test]
fn a_cleaned_cache_is_no_candidate_until_written_to_again() {
    use std::os::unix::fs::MetadataExt;
    // A Gradle cache keeps its lock files and gc.properties, and its
    // directories while they hold them.
    let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
    fs::create_dir_all(cache.join("hashes/empty")).unwrap();
    fs::write(cache.join("hashes/fileHashes.lock"), "").unwrap();
    fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
    fs::write(cache.join("gc.properties"), "").unwrap();
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    assert_eq!(preview.candidates.len(), 1);
    let cleaned = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!(cleaned.removed, 2, "{:?}", cleaned.details);
    fs::create_dir_all(cache.join("hashes/empty")).unwrap();
    // Only kept files and an empty directory: measured, never offered.
    let emptied = measured(&config, at, &idle);
    assert!(emptied.candidates.is_empty(), "{:?}", emptied.candidates);
    let root = config.home.join(".gradle/caches");
    let row = emptied.usage.iter().find(|u| u.path == root).unwrap();
    let own = fs::metadata(&cache).unwrap().blocks() * 512;
    assert!(row.bytes >= own && own > 0, "{row:?}");
    // Written to again, it is a candidate again.
    fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
    let again = measured(&config, at, &idle);
    assert_eq!(again.candidates.len(), 1);
    assert_eq!(again.candidates[0].path, cache);
    assert!(again.candidates[0].eligible);
}

// A node_modules with several files under one package directory.
fn node_modules() -> (tempfile::TempDir, Config, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let project = home.join("Projects/web");
    let modules = project.join("node_modules");
    fs::create_dir_all(modules.join("pkg/lib")).unwrap();
    fs::write(project.join("package.json"), "{}").unwrap();
    fs::write(project.join("package-lock.json"), "{}").unwrap();
    for name in ["a.js", "b.js", "c.js", "lib/d.js"] {
        fs::write(modules.join("pkg").join(name), name).unwrap();
    }
    (temp, config(&home), modules)
}
fn files(path: &Path) -> usize {
    fs::read_dir(path)
        .unwrap()
        .flatten()
        .map(|entry| match entry.file_type().unwrap().is_dir() {
            true => files(&entry.path()),
            false => 1,
        })
        .sum()
}
fn history(config: &Config) -> Vec<Run> {
    state::load(&state::directory(config).join("history.json"))
        .unwrap()
        .unwrap_or_default()
}
struct Full;
impl Full {
    fn on(names: &[&'static str]) -> Self {
        state::FULL.with_borrow_mut(|full| *full = names.to_vec());
        Self
    }
}
impl Drop for Full {
    fn drop(&mut self) {
        state::FULL.with_borrow_mut(Vec::clear);
    }
}
// A shutdown whose budget runs out after one unlink: the loop check, one
// file, then the budget is spent. It resumes a pending marker first.
fn interrupt(config: &Config) -> Run {
    let calls = Cell::new(0);
    let expired = |_| {
        calls.set(calls.get() + 1);
        calls.get() > 2
    };
    let at = now() + 31 * DAY;
    let snapshot = measured(config, at, &idle);
    run(config, &snapshot, Trigger::Shutdown, at, &idle, &expired)
}
fn manual(config: &Config, activity: &dyn Fn(&str) -> bool) -> Run {
    let snapshot = measured(config, now(), &idle);
    run(
        config,
        &snapshot,
        Trigger::Manual,
        now(),
        activity,
        &until_deadline,
    )
}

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

// Cargo 1.100's check-only profile: both locks and one unit, no
// incremental/. Without build/ it is no longer recognizable as a profile.
fn checked_profile() -> (tempfile::TempDir, Config, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let profile = home.join("Projects/p/target/debug");
    let unit = profile.join("build/pkg/0123456789abcdef");
    fs::create_dir_all(unit.join("fingerprint")).unwrap();
    fs::create_dir(profile.join("examples")).unwrap();
    for name in [".cargo-build-lock", ".cargo-lock"] {
        fs::write(profile.join(name), "").unwrap();
    }
    fs::write(unit.join("fingerprint/lib-pkg"), "fingerprint").unwrap();
    (temp, config(&home), profile)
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
            slice: super::SLICE,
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

// Cold node_modules in several projects, past the warm window but inside
// retention at `at`: only free space selects them.
fn cold_projects(count: usize) -> (tempfile::TempDir, Config, Vec<PathBuf>, u64) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let mut config = config(&home);
    config.policy.auto_enabled = true;
    let modules = (0..count)
        .map(|i| {
            let project = home.join(format!("Projects/web{i}"));
            fs::create_dir_all(project.join("node_modules/pkg")).unwrap();
            for manifest in ["package.json", "package-lock.json"] {
                fs::write(project.join(manifest), "{}").unwrap();
            }
            fs::write(project.join("node_modules/pkg/index.js"), "module").unwrap();
            project.join("node_modules")
        })
        .collect();
    (temp, config, modules, now() + 3 * DAY)
}
#[test]
fn pressure_rechecks_free_space_between_caches_and_stops_at_the_target() {
    use crate::model::GIB;
    let (_temp, config, _, at) = cold_projects(3);
    let snapshot = measured(&config, at, &idle);
    let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
    // The first changed after the scan: refused, and pressure goes on.
    fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
    // Low when planned and before each of the first two; the target is
    // reached before the third.
    let reads = Cell::new(0);
    let available = |_: &Path| {
        reads.set(reads.get() + 1);
        Ok(if reads.get() <= 3 {
            10 * GIB
        } else {
            200 * GIB
        })
    };
    let cleanup = Cleanup {
        config: &config,
        owners: Owners::All,
        activity: &idle,
        expired: &until_deadline,
        available: &available,
        proc: Path::new("/proc"),
        slice: super::SLICE,
    };
    let cancel = AtomicBool::new(false);
    let pressure = |trigger| {
        let _operation = state::lock(&config).unwrap();
        let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 600, at);
        run.unwrap()
    };
    // Housekeeping finds nothing old enough.
    assert_eq!(pressure(Trigger::Housekeeping).removed, 0);
    reads.set(0);
    let run = pressure(Trigger::Pressure);
    assert_eq!((run.removed, run.skipped), (1, 1), "{:?}", run.details);
    assert!(noted(&run, "Artifact changed since scan"));
    assert_eq!(reads.get(), 4);
    assert_eq!(files(&order[0]), 2);
    assert_eq!(files(&order[1]), 0);
    assert_eq!(files(&order[2]), 1);
    // Unknown free space stops pressure before it removes anything.
    let unknown = |_: &Path| anyhow::bail!("statvfs failed");
    let cleanup = Cleanup {
        available: &unknown,
        ..cleanup
    };
    let _operation = state::lock(&config).unwrap();
    let run = cleanup.run(
        &config.policy,
        &snapshot,
        Trigger::Pressure,
        &cancel,
        600,
        at,
    );
    let run = run.unwrap();
    assert_eq!(run.removed, 0);
    assert!(noted(&run, "Free space unavailable"));
    assert_eq!(files(&order[2]), 1);
}

#[test]
fn a_pressure_run_goes_on_past_a_skipped_selection_to_other_cold_caches() {
    use crate::model::{GIB, replan};
    let (_temp, config, _, at) = cold_projects(3);
    let mut snapshot = measured(&config, at, &idle);
    let order: Vec<_> = snapshot.candidates.iter().map(|c| c.path.clone()).collect();
    // The oldest looks large enough to reach the target alone, so the
    // plan selects only it, and it changed after the scan.
    snapshot.candidates[0].bytes = 200 * GIB;
    let planned = replan(&snapshot, &config.policy, at, Trigger::Pressure, 10 * GIB);
    let selected: Vec<_> = planned.candidates.iter().filter(|c| c.eligible).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].path, order[0]);
    fs::write(order[0].join("pkg/new.js"), "installed again").unwrap();
    // Each cache removed stands in for 70 GiB: the target of 150 GiB is
    // reached once the other two are gone.
    let gone = || order.iter().filter(|m| files(m) == 0).count() as u64;
    let available = |_: &Path| Ok(10 * GIB + 70 * GIB * gone());
    let cleanup = Cleanup {
        available: &available,
        activity: &idle,
        ..Cleanup::live(&config)
    };
    let _operation = state::lock(&config).unwrap();
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(
        &config.policy,
        &snapshot,
        Trigger::Pressure,
        &cancel,
        600,
        at,
    );
    let run = run.unwrap();
    assert_eq!((run.removed, run.skipped), (2, 1), "{:?}", run.details);
    assert!(noted(&run, "Artifact changed since scan"));
    assert_eq!(files(&order[0]), 2);
    assert_eq!(gone(), 2);
}

// Both Cargo layouts with a build-script run unit (run output and out/),
// the compile units around it and a binary hard-linked at the root.
fn build_script_profile(legacy: bool) -> (tempfile::TempDir, Config, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let profile = home.join("Projects/p/target/debug");
    let (locks, entries): (&[&str], &[&str]) = if legacy {
        (
            &[".cargo-lock"],
            &[
                ".fingerprint/pkg-0a/run-build-script-build-script-build",
                ".fingerprint/pkg-0a/run-build-script-build-script-build.json",
                ".fingerprint/app-0b/bin-app",
                "build/pkg-0a/out/gen.rs",
                "build/pkg-0a/output",
                "build/pkg-0a/root-output",
                "deps/libpkg-0a.rlib",
                "deps/app-0b",
            ],
        )
    } else {
        (
            &[".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"],
            &[
                "build/pkg/0123456789abcdef/fingerprint/run-build-script-build-script-build",
                "build/pkg/0123456789abcdef/out/gen.rs",
                "build/pkg/0123456789abcdef/run/output",
                "build/pkg/0123456789abcdef/run/root-output",
                "build/pkg/fedcba9876543210/fingerprint/lib-pkg",
                "build/pkg/fedcba9876543210/out/libpkg.rlib",
                "build/app/00112233445566aa/fingerprint/bin-app",
                "build/app/00112233445566aa/out/app-0b",
                "incremental/app-1abc/s-h0-x1/query-cache.bin",
            ],
        )
    };
    for name in locks {
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join(name), "").unwrap();
    }
    for entry in entries {
        let path = profile.join(entry);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, entry).unwrap();
    }
    let binary = entries.iter().find(|e| e.ends_with("app-0b")).unwrap();
    fs::hard_link(profile.join(binary), profile.join("app")).unwrap();
    (temp, config(&home), profile)
}
fn tree_files(path: &Path) -> std::collections::BTreeSet<PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    for entry in fs::read_dir(path).unwrap().flatten() {
        match entry.file_type().unwrap().is_dir() {
            true => found.extend(tree_files(&entry.path())),
            false => _ = found.insert(entry.path()),
        }
    }
    found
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
            let fingerprint = |path: &&PathBuf| super::fingerprint(&profile, path);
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

// An agent scratch root beside a cold node_modules, and a fake /proc
// whose only process uses nothing.
const SESSION: &str = "0b5e7c1a-1111-4222-8333-944455556666";
const OTHER: &str = "7d731a9d-dcc5-48cd-81ed-2f12bf9c30c3";
struct Scratch {
    _temp: tempfile::TempDir,
    config: Config,
    root: PathBuf,
    proc: PathBuf,
}
impl Scratch {
    fn new() -> Self {
        let (temp, mut config, _) = node_modules();
        config.policy.auto_enabled = true;
        let root = config.home.join(format!("t/claude-{}", caches::uid()));
        config.agent_scratch = Some(root.clone());
        let proc = config.home.join("proc");
        fs::create_dir_all(proc.join("123")).unwrap();
        fs::write(proc.join("123/cmdline"), b"pipewire\0").unwrap();
        let scratch = Self {
            _temp: temp,
            config,
            root,
            proc,
        };
        for id in [SESSION, OTHER] {
            let session = scratch.session(id);
            for directory in ["scratchpad", "tasks", "started"] {
                fs::create_dir_all(session.join(directory)).unwrap();
            }
            fs::write(session.join("scratchpad/notes.md"), vec![b'n'; 9000]).unwrap();
        }
        scratch
    }
    fn session(&self, id: &str) -> PathBuf {
        self.root.join("-p").join(id)
    }
    fn measured(&self, at: u64) -> Snapshot {
        let cancel = AtomicBool::new(false);
        let (config, proc) = (&self.config, &self.proc);
        let quick = (scan::Observation::Quick(None), now());
        let mut snapshot =
            scan::scan_with_activity(config, &config.policy, &cancel, &idle, proc, quick).unwrap();
        plan(&mut snapshot, &config.policy, at, Trigger::Manual, u64::MAX);
        snapshot
    }
    // A cleanup as the service or tend runs it, here with little space.
    fn run(&self, snapshot: &Snapshot, trigger: Trigger, owners: &[&str]) -> Run {
        let owners: Vec<_> = owners.iter().map(|id| self.session(id)).collect();
        let low = |_: &Path| Ok(crate::model::GIB);
        let cleanup = Cleanup {
            owners: match owners.as_slice() {
                [] => Owners::All,
                named => Owners::Only(named),
            },
            activity: &idle,
            available: &low,
            proc: &self.proc,
            ..Cleanup::live(&self.config)
        };
        let _operation = state::lock(&self.config).unwrap();
        let cancel = AtomicBool::new(false);
        let policy = &self.config.policy;
        let run = cleanup.run(policy, snapshot, trigger, &cancel, 60, now());
        run.unwrap()
    }
    fn sessions(snapshot: &Snapshot) -> Vec<&crate::model::Candidate> {
        let kind = |c: &&crate::model::Candidate| c.kind == crate::model::AGENT_SCRATCH;
        snapshot.candidates.iter().filter(kind).collect()
    }
}

#[test]
fn agent_sessions_are_listed_and_removed_only_when_a_request_names_one() {
    use crate::model::{AGENT_SCRATCH, ON_REQUEST};
    let scratch = Scratch::new();
    let (root, slug) = (&scratch.root, scratch.root.join("-p"));
    // Measured as usage only: other layouts, other names, symlinks.
    fs::create_dir_all(root.join("bundled-skills/2.1.331")).unwrap();
    fs::write(
        root.join("bundled-skills/2.1.331/SKILL.md"),
        vec![b's'; 9000],
    )
    .unwrap();
    fs::write(root.join(format!("cache-break-state-{SESSION}.json")), "{}").unwrap();
    let upper = SESSION.to_uppercase();
    for name in ["not-a-session", upper.as_str(), &SESSION[..35]] {
        fs::create_dir_all(slug.join(name)).unwrap();
        fs::write(slug.join(name).join("file"), "kept").unwrap();
    }
    let nested = scratch.session(SESSION).join("scratchpad").join(OTHER);
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join(OTHER)).unwrap();
    let elsewhere = scratch.config.home.join("elsewhere");
    fs::create_dir_all(elsewhere.join(OTHER)).unwrap();
    let linked = "11111111-2222-4333-8444-555555555555";
    std::os::unix::fs::symlink(elsewhere.join(OTHER), slug.join(linked)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("-linked")).unwrap();
    let at = now() + 31 * DAY;
    let snapshot = scratch.measured(at);
    let sessions = Scratch::sessions(&snapshot);
    let paths: Vec<_> = sessions.iter().map(|c| c.path.clone()).collect();
    assert_eq!(paths, [scratch.session(SESSION), scratch.session(OTHER)]);
    for session in &sessions {
        // Its own owner, with size and last use, never reclaimable now.
        assert_eq!(session.project, session.path);
        assert!(session.bytes >= 9000 && session.newest > 0, "{session:?}");
        assert!(!session.eligible && !session.protected && !session.activity_blocked);
        assert_eq!(session.reason, ON_REQUEST);
    }
    let usage = snapshot.usage.iter().find(|u| &u.path == root).unwrap();
    assert_eq!(usage.category, "agent scratch");
    let listed: u64 = sessions.iter().map(|c| c.bytes).sum();
    assert!(usage.bytes >= listed + 9000, "{usage:?}");
    assert!(snapshot.candidates.iter().any(|c| c.eligible));
    // No unattended trigger, and no manual cleanup that names no owner,
    // touches a session, under pressure or not.
    for trigger in [
        Trigger::Shutdown,
        Trigger::Housekeeping,
        Trigger::Pressure,
        Trigger::Manual,
    ] {
        scratch.run(&snapshot, trigger, &[]);
        for id in [SESSION, OTHER] {
            assert!(scratch.session(id).join("scratchpad/notes.md").exists());
        }
    }
    // Named, it goes, written just now or not; the other stays.
    let snapshot = scratch.measured(now());
    let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
    assert!(!scratch.session(SESSION).exists());
    assert!(scratch.session(OTHER).join("scratchpad/notes.md").exists());
    assert!(slug.join("not-a-session/file").exists());
    assert!(caches::recognized(
        &scratch.config,
        &crate::model::Candidate {
            path: scratch.session(OTHER),
            kind: AGENT_SCRATCH.into(),
            ..Default::default()
        }
    ));
    // Changed since the scan: refused like any other candidate.
    fs::write(scratch.session(OTHER).join("tasks/new"), "new").unwrap();
    let run = scratch.run(&snapshot, Trigger::Manual, &[OTHER]);
    assert_eq!((run.removed, run.skipped), (0, 1));
    assert!(noted(&run, "Artifact changed since scan"));
}

#[test]
fn an_agent_session_in_use_is_marked_and_refused() {
    use crate::model::SESSION_IN_USE;
    type Uses = fn(&Path, &Path);
    let uses: [(&str, Uses); 5] = [
        ("its id on a command line", |process, _| {
            let command = format!("claude\0--session-id={SESSION}\0");
            fs::write(process.join("cmdline"), command).unwrap();
        }),
        ("its working directory", |process, session| {
            fs::write(process.join("cmdline"), "bash\0").unwrap();
            let cwd = session.join("scratchpad");
            std::os::unix::fs::symlink(cwd, process.join("cwd")).unwrap();
        }),
        ("an open file", |process, session| {
            fs::write(process.join("cmdline"), "bash\0").unwrap();
            fs::create_dir(process.join("fd")).unwrap();
            let file = session.join("scratchpad/notes.md");
            std::os::unix::fs::symlink(file, process.join("fd/3")).unwrap();
        }),
        ("a process that cannot be read", |process, _| {
            fs::create_dir_all(process.join("cmdline")).unwrap();
        }),
        (
            "its id on a privileged process's command line",
            |process, _| {
                let command = format!("resume\0{SESSION}\0");
                fs::write(process.join("cmdline"), command).unwrap();
                deny_descriptors(process);
            },
        ),
    ];
    // What the kernel does for a process holding privileges the reader
    // lacks: its descriptors are refused.
    fn deny_descriptors(process: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(process.join("fd")).unwrap();
        fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o000)).unwrap();
    }
    fn allow_descriptors(process: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o700));
    }
    // Such a process that does not name a session uses none.
    let scratch = Scratch::new();
    let privileged = scratch.proc.join("789");
    fs::create_dir(&privileged).unwrap();
    fs::write(privileged.join("cmdline"), "Hyprland\0").unwrap();
    deny_descriptors(&privileged);
    let snapshot = scratch.measured(now());
    assert!(
        Scratch::sessions(&snapshot)
            .iter()
            .all(|c| !c.activity_blocked)
    );
    allow_descriptors(&privileged);
    for (case, uses) in uses {
        let scratch = Scratch::new();
        let process = scratch.proc.join("456");
        fs::create_dir(&process).unwrap();
        uses(&process, &scratch.session(SESSION));
        let snapshot = scratch.measured(now());
        let sessions = Scratch::sessions(&snapshot);
        let in_use = |id: &str| {
            let session = sessions.iter().find(|c| c.path == scratch.session(id));
            let session = session.unwrap();
            assert!(!session.eligible, "{case}");
            (session.activity_blocked, session.reason == SESSION_IN_USE)
        };
        assert_eq!(in_use(SESSION), (true, true), "{case}");
        let everything = case.contains("cannot be read");
        assert_eq!(in_use(OTHER), (everything, everything), "{case}");
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!((run.removed, run.skipped), (0, 1), "{case}");
        assert!(noted(&run, SESSION_IN_USE), "{case}: {:?}", run.details);
        assert!(
            scratch
                .session(SESSION)
                .join("scratchpad/notes.md")
                .exists()
        );
        // Once that process is gone the same request removes it.
        allow_descriptors(&process);
        fs::remove_dir_all(&process).unwrap();
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!(
            (run.removed, run.skipped),
            (1, 0),
            "{case}: {:?}",
            run.details
        );
        assert!(!scratch.session(SESSION).exists(), "{case}");
    }
}

#[test]
fn a_named_session_is_unlinked_without_following_anything_out_of_it() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    let session = scratch.session(SESSION);
    let outside = scratch.config.home.join("outside");
    fs::create_dir_all(outside.join("dir")).unwrap();
    fs::create_dir_all(outside.join("repo.git/objects")).unwrap();
    for (name, contents) in [
        ("keep.txt", "kept"),
        ("dir/inner.txt", "inner"),
        ("hard.txt", "linked"),
        ("repo.git/HEAD", "ref: refs/heads/main"),
        ("repo.git/objects/blob", "object"),
    ] {
        fs::write(outside.join(name), contents).unwrap();
    }
    symlink(outside.join("keep.txt"), session.join("tasks/a.output")).unwrap();
    symlink(outside.join("dir"), session.join("dir-link")).unwrap();
    fs::hard_link(outside.join("hard.txt"), session.join("hard")).unwrap();
    // A nested repository, a worktree and a link pointing at a repository
    // outside, and source manifests and lock files beside them.
    let repo = session.join("scratchpad/repo");
    fs::create_dir_all(repo.join(".git/objects/ab")).unwrap();
    for name in [
        ".git/HEAD",
        ".git/objects/ab/cd",
        "Cargo.toml",
        "package.json",
    ] {
        fs::write(repo.join(name), name).unwrap();
    }
    for name in ["Cargo.lock", "index.lock"] {
        fs::write(repo.join(name), name).unwrap();
    }
    fs::create_dir_all(session.join("scratchpad/worktree")).unwrap();
    let gitdir = format!("gitdir: {}", outside.join("repo.git").display());
    fs::write(session.join("scratchpad/worktree/.git"), gitdir).unwrap();
    fs::create_dir_all(session.join("scratchpad/linked")).unwrap();
    symlink(
        outside.join("repo.git"),
        session.join("scratchpad/linked/.git"),
    )
    .unwrap();
    // A socket and a FIFO a session left behind.
    let socket = std::os::unix::net::UnixListener::bind(session.join("s")).unwrap();
    drop(socket);
    rustix::fs::mknodat(
        rustix::fs::CWD,
        session.join("fifo"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    let snapshot = scratch.measured(now());
    let listed = Scratch::sessions(&snapshot);
    let candidate = listed.iter().find(|c| c.path == session).unwrap();
    assert!(!candidate.protected, "{candidate:?}");
    // Stopped after one unlink: kept for a request that names it again.
    let before = files(&session);
    let expired = |_| files(&session) < before;
    let named = [session.clone()];
    let stopped = {
        let _operation = state::lock(&scratch.config).unwrap();
        let cleanup = Cleanup {
            owners: Owners::Only(&named),
            activity: &idle,
            expired: &expired,
            available: &plenty,
            proc: &scratch.proc,
            ..Cleanup::live(&scratch.config)
        };
        let cancel = AtomicBool::new(false);
        let policy = &scratch.config.policy;
        let run = cleanup.run(policy, &snapshot, Trigger::Manual, &cancel, 60, now());
        run.unwrap()
    };
    assert_eq!(stopped.partial, vec![session.clone()], "{stopped:?}");
    let marked = state::interrupted(&scratch.config).unwrap();
    assert_eq!(marked[0].kind, crate::model::AGENT_SCRATCH);
    assert!(caches::resumable(&scratch.config, &marked[0].candidate()));
    // Neither an unattended run nor a request for everything finishes it.
    for trigger in [Trigger::Shutdown, Trigger::Pressure, Trigger::Manual] {
        let run = scratch.run(&snapshot, trigger, &[]);
        assert!(run.resumed.is_empty(), "{trigger:?}");
        assert_eq!(state::interrupted(&scratch.config).unwrap(), marked);
    }
    let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!(run.resumed, vec![session.clone()], "{:?}", run.details);
    assert!(!session.exists());
    assert!(state::interrupted(&scratch.config).unwrap().is_empty());
    assert!(scratch.session(OTHER).exists());
    for (name, contents) in [
        ("keep.txt", "kept"),
        ("dir/inner.txt", "inner"),
        ("hard.txt", "linked"),
        ("repo.git/HEAD", "ref: refs/heads/main"),
        ("repo.git/objects/blob", "object"),
    ] {
        assert_eq!(fs::read_to_string(outside.join(name)).unwrap(), contents);
    }
}
