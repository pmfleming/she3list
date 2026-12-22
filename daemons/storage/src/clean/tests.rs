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

mod locks;
mod pressure;
mod resume;
mod sessions;
