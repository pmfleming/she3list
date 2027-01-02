use super::{Cleanup, Owner, Owners, Path, PathBuf, caches};
use crate::model::{
    Candidate, Category, Config, DAY, Held, Kind, Pins, Policy, Reason, Run, Snapshot, Trigger,
    attended_only, now, plan,
};
use crate::scan;
use crate::state::{Kept, made as state};
use storage_api::model::{Leftover, WaitsFor};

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
fn idle(_: Kind) -> bool {
    false
}
// Free space far above any target: never pressure.
fn plenty(_: &Path) -> anyhow::Result<u64> {
    Ok(u64::MAX)
}
fn until_deadline(deadline: Instant) -> bool {
    Instant::now() >= deadline
}
fn measured(config: &Config, at: u64, activity: &dyn Fn(Kind) -> bool) -> Snapshot {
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
// One cleanup.
fn run(
    config: &Config,
    snapshot: &Snapshot,
    trigger: Trigger,
    at: u64,
    activity: &dyn Fn(Kind) -> bool,
    expired: &dyn Fn(Instant) -> bool,
) -> Run {
    let holder = Owner::assumed(config);
    let cleanup = Cleanup {
        owners: Owners::All,
        holder: &holder,
        activity,
        expired,
        available: &plenty,
        proc: Path::new("/proc"),
        slice: super::SLICE,
        pause: &|| (),
    };
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(&config.policy, snapshot, trigger, &cancel, 30, at);
    run.unwrap()
}
fn noted(run: &Run, prefix: &str) -> bool {
    run.details.iter().any(|d| d.contains(prefix))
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
    state::load(config, Kept::History).unwrap_or_default()
}
// What has left its cache and is still there, without the links that say from where, and
// where else.
fn on_its_way(config: &Config) -> usize {
    tree_files(&state::removals(config))
        .iter()
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            !written_down(path) && !name.starts_with("at-")
        })
        .count()
}
// A link that says something about what has left its cache.
fn written_down(path: &Path) -> bool {
    let words = ["of", "in", "from", "upto"];
    path.is_symlink() && (path.extension()).is_some_and(|it| words.iter().any(|word| it == *word))
}
// What has left its cache, as callers see it.
fn left_over(config: &Config) -> Vec<Leftover> {
    crate::clean::settle(&Owner::assumed(config), &Pins::of(&config.policy))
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
// A shutdown whose budget runs out as soon as one file of these is deleted.
fn interrupt(config: &Config, cache: &Path) -> Run {
    // Also when it is taken to a folder beside it, with a link to where it was.
    let owner = cache.parent().unwrap();
    let links = || tree_files(owner).into_iter().filter(|it| written_down(it));
    let count = || tree_files(owner).len() - links().count() + on_its_way(config);
    let before = count();
    let expired = |_| count() < before;
    let at = now() + 31 * DAY;
    let snapshot = measured(config, at, &idle);
    run(config, &snapshot, Trigger::Shutdown, at, &idle, &expired)
}
fn manual(config: &Config, activity: &dyn Fn(Kind) -> bool) -> Run {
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
        let holder = Owner::assumed(&self.config);
        let cleanup = Cleanup {
            owners: match owners.as_slice() {
                [] => Owners::All,
                named => Owners::Only(named),
            },
            activity: &idle,
            available: &low,
            proc: &self.proc,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let policy = &self.config.policy;
        let run = cleanup.run(policy, snapshot, trigger, &cancel, 60, now());
        run.unwrap()
    }
    fn sessions(snapshot: &Snapshot) -> Vec<&Candidate> {
        let kind = |c: &&Candidate| c.kind == Kind::AgentScratch;
        snapshot.candidates.iter().filter(kind).collect()
    }
}

mod domain;
mod guards;
mod left;
mod locks;
mod pressure;
mod room;
mod sessions;
mod stopped;
