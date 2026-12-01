use crate::{model::*, scan, state};
use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, Mode, OFlags};
use std::{
    fs::{self, File, Metadata},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

// Resolve every directory component with O_NOFOLLOW. Subsequent effects are
// relative to an open directory, never a freshly resolved absolute pathname.
fn directory(path: &Path) -> Result<File> {
    ensure!(path.is_absolute(), "Absolute artifact path required");
    let mut fd: File = rustix::fs::open(
        "/",
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => {
                fd = rustix::fs::openat(
                    &fd,
                    name,
                    OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                    Mode::empty(),
                )?
                .into()
            }
            _ => anyhow::bail!("Non-normal artifact path"),
        }
    }
    Ok(fd)
}
// tree() groups files by parent. Keep a single validated directory descriptor,
// bounding descriptor use while avoiding an absolute no-follow walk per file.
#[derive(Default)]
struct ParentDirectory {
    current: Option<(PathBuf, File)>,
    #[cfg(test)]
    opens: usize,
}
impl ParentDirectory {
    fn get(&mut self, path: &Path, expected: &Metadata) -> Result<&File> {
        if self
            .current
            .as_ref()
            .is_none_or(|(current, _)| current != path)
        {
            let fd = directory(path)?;
            let actual = fd.metadata()?;
            ensure!(
                actual.dev() == expected.dev() && actual.ino() == expected.ino(),
                "Artifact parent replaced"
            );
            self.current = Some((path.into(), fd));
            #[cfg(test)]
            {
                self.opens += 1;
            }
        }
        Ok(&self.current.as_ref().unwrap().1)
    }
}
fn same(meta: &Metadata, actual: &rustix::fs::Stat) -> bool {
    meta.dev() == actual.st_dev
        && meta.ino() == actual.st_ino
        && meta.len() == actual.st_size as u64
        && meta.mtime() == actual.st_mtime
        && meta.mtime_nsec() as u64 == actual.st_mtime_nsec
        && meta.ctime() == actual.st_ctime
        && meta.ctime_nsec() as u64 == actual.st_ctime_nsec
}
fn unchanged(a: &rustix::fs::Stat, b: &rustix::fs::Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
        && a.st_nlink == b.st_nlink
        && a.st_mode == b.st_mode
}
fn allowed(config: &Config, candidate: &Candidate) -> bool {
    if candidate
        .path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    if candidate.kind == "logs" {
        return config
            .workspace_roots
            .iter()
            .any(|root| candidate.path.starts_with(root) && candidate.path != *root)
            && scan::completed_logs(&candidate.path);
    }
    if candidate.kind == "cargo" {
        return config
            .workspace_roots
            .iter()
            .any(|root| candidate.path.starts_with(root) && candidate.path != *root)
            && scan::profile(&candidate.path);
    }
    if candidate.kind == "cargo-shared" {
        return candidate
            .path
            .starts_with(config.home.join(".cache/rqlens/helpers"))
            && scan::profile(&candidate.path);
    }
    if matches!(candidate.kind.as_str(), "cargo-aux" | "node-modules") {
        return config
            .workspace_roots
            .iter()
            .any(|root| candidate.path.starts_with(root) && candidate.path != *root)
            && if candidate.kind == "cargo-aux" {
                scan::auxiliary(&candidate.path)
            } else {
                scan::node_modules(&candidate.path)
            };
    }
    if candidate.kind == "cargo-registry" {
        return candidate.path.parent()
            == Some(config.home.join(".cargo/registry/cache").as_path())
            || candidate.path.parent().and_then(Path::parent)
                == Some(config.home.join(".cargo/registry/src").as_path());
    }
    if candidate.kind == "playwright" {
        return candidate.path.parent() == Some(config.home.join(".cache/ms-playwright").as_path())
            && scan::playwright(&candidate.path);
    }
    let roots: &[&str] = match candidate.kind.as_str() {
        "node" => &[
            ".npm/_cacache/content-v2/sha512",
            ".npm/_npx",
            ".cache/bun",
            ".cache/.bun/install/cache",
        ],
        "gradle" => &[".gradle/caches"],
        "python" => &[".cache/pip"],
        _ => &[],
    };
    roots
        .iter()
        .any(|root| candidate.path.parent() == Some(config.home.join(root).as_path()))
}

// What establishes that the tree on disk is the one cleanup may remove.
enum Expect<'a> {
    // The identity measured by the scan the plan came from.
    Measured(u64),
    // An earlier removal that stopped mid-tree. Its own unlinks changed the
    // fingerprint, so instead: the same root directory, and nothing in the
    // remaining tree written after that removal's last unlink. Every other
    // guard (recognition, containment, locks, tools, tracked source,
    // per-file identity) is unchanged.
    Resume(&'a Interrupted),
}
struct Removal {
    // Every measured file was visited and the empty directories pruned.
    complete: bool,
    // Something was unlinked, so the tree is no longer what it was.
    changed: bool,
    root: (u64, u64),
}
// The tree is not the one interrupted: forget the resumption, delete nothing.
#[derive(Debug)]
struct Stale(&'static str);
impl std::fmt::Display for Stale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Stale {}

#[allow(clippy::too_many_arguments)]
fn remove(
    config: &Config,
    candidate: &Candidate,
    expect: Expect,
    cancel: &AtomicBool,
    deadline: Instant,
    stop: &dyn Fn() -> bool,
    run: &mut Run,
    activity: &dyn Fn(&str) -> bool,
) -> Result<Removal> {
    let root = directory(&candidate.path)?;
    let root_meta = root.metadata()?;
    if let Expect::Resume(marker) = expect
        && (root_meta.dev(), root_meta.ino()) != (marker.dev, marker.ino)
    {
        return Err(Stale("Cache directory replaced since the interruption").into());
    }
    let cargo = matches!(candidate.kind.as_str(), "cargo" | "cargo-shared");
    ensure!(
        candidate.kind != "logs" || scan::completed_logs(&candidate.path),
        "Log completion changed"
    );
    let _cargo_lock = if cargo {
        Some(scan::cargo_lock(&candidate.path)?)
    } else {
        None
    };
    let _extra_locks = match candidate.kind.as_str() {
        "cargo-aux" => scan::auxiliary_locks(&candidate.path)?,
        "cargo-registry" => scan::cargo_cache_locks(&config.home)?,
        _ => vec![],
    };
    ensure!(!activity(&candidate.kind), "Active ecosystem tools");
    let source_guard = cargo || matches!(candidate.kind.as_str(), "cargo-aux" | "logs");
    let links = matches!(
        candidate.kind.as_str(),
        "node" | "node-modules" | "playwright"
    );
    let tree = scan::tree(&candidate.path, source_guard, links, cancel, deadline)?;
    match expect {
        Expect::Measured(fingerprint) => {
            ensure!(
                tree.fingerprint == fingerprint,
                "Artifact changed since scan"
            )
        }
        Expect::Resume(marker) => {
            if tree.written > marker.at_ns {
                return Err(Stale("Cache written since the interruption").into());
            }
        }
    }
    ensure!(
        root_meta.ino() == fs::metadata(&candidate.path)?.ino(),
        "Artifact root replaced"
    );
    if let Some(repo) = candidate
        .path
        .ancestors()
        .skip(1)
        .find(|p| scan::repository(p))
    {
        ensure!(
            !scan::tracked(repo)?
                .iter()
                .any(|p| p.starts_with(&candidate.path)),
            "Artifact now contains tracked source"
        );
    }
    // Download caches use both POSIX and BSD locks where present. Preserve every
    // lock inode, including those not currently locked, for subsequent users.
    let mut locks = Vec::new();
    for (path, _) in &tree.files {
        if is_lock(path) {
            // Cargo's only synchronization inode is .cargo-lock (already held
            // read-only above). Build outputs can contain read-only Cargo.lock
            // or other *.lock data files; preserve them without opening writable.
            if candidate.kind.starts_with("cargo") || lock_manifest(path) {
                continue;
            }
            use std::os::unix::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(OFlags::NOFOLLOW.bits() as i32)
                .open(path)?;
            rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
            rustix::fs::fcntl_lock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
            locks.push(file);
        }
    }
    ensure!(!activity(&candidate.kind), "Cache became active");

    let parents: std::collections::BTreeMap<_, _> = tree
        .dirs
        .iter()
        .map(|(path, meta)| (path.as_path(), meta))
        .collect();
    let mut unlinked = std::collections::HashMap::new();
    let mut parent_directory = ParentDirectory::default();
    let mut removal = Removal {
        complete: true,
        changed: false,
        root: (root_meta.dev(), root_meta.ino()),
    };
    for (path, meta) in &tree.files {
        if stop() {
            removal.complete = false;
            break;
        }
        if is_lock(path)
            || path
                .file_name()
                .is_some_and(|n| n == ".storage-completed.json")
        {
            continue;
        }
        let parent = path.parent().context("Artifact parent")?;
        let expected_parent = parents.get(parent).context("Unmeasured parent")?;
        let fd = parent_directory.get(parent, expected_parent)?;
        let name = path.file_name().unwrap();
        let actual = rustix::fs::statat(fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let inode = (actual.st_dev, actual.st_ino);
        let expected = unlinked.get(&inode);
        ensure!(
            expected.map_or_else(|| same(meta, &actual), |last| unchanged(last, &actual)),
            "Artifact changed before deletion"
        );
        // Keep an inode handle for internally hard-linked Cargo outputs. Our own
        // unlink changes ctime/link count; record exactly that resulting metadata
        // rather than treating every later link as an external write.
        let handle = rustix::fs::openat(
            fd,
            name,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        ensure!(
            unchanged(&actual, &rustix::fs::fstat(&handle)?),
            "Artifact replaced before deletion"
        );
        rustix::fs::unlinkat(fd, name, AtFlags::empty())?;
        removal.changed = true;
        if actual.st_nlink == 1 {
            run.reclaimed += actual.st_blocks as u64 * 512;
        }
        run.removed += 1;
        if actual.st_nlink > 1 {
            unlinked.insert(inode, rustix::fs::fstat(&handle)?);
        } else {
            unlinked.remove(&inode);
        }
    }
    // Keep the profile root and all lock-bearing ancestors. Removing empty
    // directories cannot erase newly created files: ENOTEMPTY leaves them intact.
    for (path, meta) in tree.dirs.iter().rev() {
        if !removal.complete || path == &candidate.path {
            continue;
        }
        if stop() {
            removal.complete = false;
            break;
        }
        let parent_path = path.parent().unwrap();
        let parent = parent_directory.get(
            parent_path,
            parents
                .get(parent_path)
                .context("Unmeasured directory parent")?,
        )?;
        let actual =
            rustix::fs::statat(parent, path.file_name().unwrap(), AtFlags::SYMLINK_NOFOLLOW)?;
        if meta.ino() == actual.st_ino
            && meta.dev() == actual.st_dev
            && rustix::fs::unlinkat(parent, path.file_name().unwrap(), AtFlags::REMOVEDIR).is_ok()
        {
            removal.changed = true;
        }
    }
    Ok(removal)
}

#[cfg(test)]
mod directory_tests {
    use super::*;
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
    }
}
fn is_lock(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|s| s == ".cargo-lock" || s.ends_with(".lock") || s == "gc.properties")
}
fn lock_manifest(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "Cargo.lock"
                    | "yarn.lock"
                    | "bun.lock"
                    | "poetry.lock"
                    | "uv.lock"
                    | "Pipfile.lock"
                    | "composer.lock"
                    | "Gemfile.lock"
                    | "flake.lock"
            )
        })
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    fn fixture(suffix: &str) -> (tempfile::TempDir, Config, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let cache = home.join(suffix);
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("data"), "reproducible data").unwrap();
        let proc = home.join("proc");
        fs::create_dir_all(proc.join("123")).unwrap();
        fs::write(proc.join("123/cmdline"), b"pipewire\0").unwrap();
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
        (temp, config, cache, proc)
    }
    #[test]
    fn shared_caches_recheck_tools_at_deletion_and_shutdown_after_tools_exit() {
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
            let (_temp, config, cache, proc) = fixture(suffix);
            if kind == "node-modules" {
                fs::write(cache.parent().unwrap().join("package.json"), "{}").unwrap();
                fs::write(cache.parent().unwrap().join("package-lock.json"), "{}").unwrap();
            }
            let original = config.home.join("source.js");
            fs::write(&original, "source").unwrap();
            if matches!(kind, "node" | "node-modules" | "playwright") {
                std::os::unix::fs::symlink(&original, cache.join("external-link")).unwrap();
            }
            fs::write(cache.join("cache.lock"), "").unwrap();
            use std::os::unix::fs::PermissionsExt;
            let manifest = cache.join("Cargo.lock");
            fs::write(&manifest, "immutable dependency manifest").unwrap();
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o444)).unwrap();
            let activity = |kind: &str| scan::active_in(kind, &proc);
            let scan = || {
                let mut snapshot = scan::scan_with_activity(
                    &config,
                    &config.policy,
                    &AtomicBool::new(false),
                    &activity,
                )
                .unwrap();
                plan(&mut snapshot, &config.policy, now() + 31 * DAY);
                snapshot
            };
            let cleanup = Cleanup {
                config: &config,
                activity: &activity,
                expired: &|deadline| Instant::now() >= deadline,
            };
            let _operation = state::lock(&config).unwrap();
            let preview = scan();
            assert_eq!(preview.candidates.len(), 1, "{suffix}");
            assert!(
                preview.candidates[0].eligible,
                "{suffix}: {:?}",
                preview.candidates
            );
            fs::write(proc.join("123/cmdline"), writer).unwrap();
            let blocked = cleanup
                .run(
                    &config.policy,
                    &preview,
                    "manual",
                    &AtomicBool::new(false),
                    30,
                    now() + 31 * DAY,
                )
                .unwrap();
            assert_eq!(blocked.removed, 0, "{suffix}");
            assert_eq!(blocked.skipped, 1);
            let active_preview = scan();
            assert!(active_preview.candidates[0].activity_blocked);
            assert!(!active_preview.candidates[0].eligible);
            fs::write(proc.join("123/cmdline"), "pipewire-pulse").unwrap();
            let run = cleanup
                .run(
                    &config.policy,
                    &active_preview,
                    "shutdown",
                    &AtomicBool::new(false),
                    30,
                    now() + 31 * DAY,
                )
                .unwrap();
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
        let (_temp, config, cache, proc) = fixture(".gradle/caches/9.0");
        let lock_path = cache.join("fileHashes.lock");
        fs::write(&lock_path, "").unwrap();
        let lock = File::open(&lock_path).unwrap();
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
        let activity = |kind: &str| scan::active_in(kind, &proc);
        let mut preview =
            scan::scan_with_activity(&config, &config.policy, &AtomicBool::new(false), &activity)
                .unwrap();
        plan(&mut preview, &config.policy, now() + 31 * DAY);
        let _operation = state::lock(&config).unwrap();
        let cleanup = Cleanup {
            config: &config,
            activity: &activity,
            expired: &|deadline| Instant::now() >= deadline,
        };
        let blocked = cleanup
            .run(
                &config.policy,
                &preview,
                "manual",
                &AtomicBool::new(false),
                30,
                now() + 31 * DAY,
            )
            .unwrap();
        assert_eq!(blocked.skipped, 1);
        assert!(cache.join("data").exists());
        drop(lock);
        assert_eq!(
            cleanup
                .run(
                    &config.policy,
                    &preview,
                    "manual",
                    &AtomicBool::new(false),
                    30,
                    now() + 31 * DAY
                )
                .unwrap()
                .removed,
            1
        );
        assert!(lock_path.exists());
    }
}

#[cfg(test)]
mod interruption_tests {
    use super::*;
    use std::cell::Cell;
    // A node_modules with several files under one package directory.
    fn fixture() -> (tempfile::TempDir, Config, PathBuf) {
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
        let config = Config {
            home: home.clone(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            policy: Policy {
                shutdown_enabled: true,
                ..Default::default()
            },
        };
        (temp, config, modules)
    }
    fn idle(_: &str) -> bool {
        false
    }
    fn measured(config: &Config, at: u64) -> Snapshot {
        let mut snapshot =
            scan::scan_with_activity(config, &config.policy, &AtomicBool::new(false), &idle)
                .unwrap();
        plan(&mut snapshot, &config.policy, at);
        snapshot
    }
    fn files(path: &Path) -> usize {
        let mut count = 0;
        for entry in fs::read_dir(path).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            count += if kind.is_dir() {
                files(&entry.path())
            } else {
                1
            };
        }
        count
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
    // Interrupt the first removal after one unlink, as an exhausted budget
    // would: the loop check, one file, then the budget is spent.
    fn interrupt(config: &Config) -> Run {
        let calls = Cell::new(0);
        let expired = |_| {
            calls.set(calls.get() + 1);
            calls.get() > 2
        };
        let _operation = state::lock(config).unwrap();
        Cleanup {
            config,
            activity: &idle,
            expired: &expired,
        }
        .run(
            &config.policy,
            &measured(config, now() + 31 * DAY),
            "shutdown",
            &AtomicBool::new(false),
            30,
            now() + 31 * DAY,
        )
        .unwrap()
    }
    fn manual(config: &Config, snapshot: &Snapshot, activity: &dyn Fn(&str) -> bool) -> Run {
        let _operation = state::lock(config).unwrap();
        Cleanup {
            config,
            activity,
            expired: &|deadline| Instant::now() >= deadline,
        }
        .run(
            &config.policy,
            snapshot,
            "manual",
            &AtomicBool::new(false),
            30,
            now(),
        )
        .unwrap()
    }

    #[test]
    fn a_full_disk_does_not_stop_deletion_or_turn_it_into_a_failure() {
        let (_temp, config, modules) = fixture();
        let checkpoint = state::directory(&config).join("running.json");
        {
            let _full = Full::on(&["running.json", "history.json"]);
            let _operation = state::lock(&config).unwrap();
            let run = Cleanup {
                config: &config,
                activity: &idle,
                expired: &|deadline| Instant::now() >= deadline,
            }
            .run(
                &config.policy,
                &measured(&config, now() + 31 * DAY),
                "shutdown",
                &AtomicBool::new(false),
                30,
                now() + 31 * DAY,
            )
            .unwrap();
            assert_eq!(run.removed, 4, "{:?}", run.details);
            assert_eq!(files(&modules), 0);
            assert!(run.error.is_empty() && !run.cancelled);
            assert!(
                run.details
                    .iter()
                    .any(|d| d.starts_with("Progress checkpoint not saved"))
            );
            assert!(
                run.details
                    .iter()
                    .any(|d| d.starts_with("History not saved"))
            );
            assert!(!checkpoint.exists() && history(&config).is_empty());
        }
        // Only history full: the finished result waits in the checkpoint and is
        // recovered once, as finished rather than interrupted.
        let (_temp, config, _) = fixture();
        let run = {
            let _full = Full::on(&["history.json"]);
            interrupt(&config)
        };
        assert!(
            run.details
                .iter()
                .any(|d| d.starts_with("History not saved"))
        );
        let saved: Run = state::load(&checkpoint_of(&config)).unwrap().unwrap();
        assert_eq!(
            (saved.id.as_str(), saved.finished_at),
            (run.id.as_str(), run.finished_at)
        );
        state::recover(&config).unwrap();
        state::recover(&config).unwrap();
        let recorded = history(&config);
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].id, run.id);
        assert_eq!(recorded[0].removed, 1);
        assert!(
            !recorded[0]
                .details
                .iter()
                .any(|d| d.starts_with("Previous cleanup interrupted"))
        );
        // A checkpoint whose run already reached history is not recorded twice.
        state::save(&checkpoint_of(&config), &recorded[0]).unwrap();
        state::recover(&config).unwrap();
        assert_eq!(history(&config).len(), 1);
        assert!(!checkpoint_of(&config).exists());
        // A dead run's checkpoint that cannot be recorded yet survives the next
        // cleanup unchanged, and is recorded once space returns.
        let dead = Run {
            id: "dead".into(),
            removed: 7,
            ..Default::default()
        };
        state::save(&checkpoint_of(&config), &dead).unwrap();
        {
            let _full = Full::on(&["history.json"]);
            let run = manual(&config, &measured(&config, now()), &idle);
            assert!(
                run.details
                    .iter()
                    .any(|d| d.starts_with("An earlier interrupted"))
            );
        }
        let kept: Run = state::load(&checkpoint_of(&config)).unwrap().unwrap();
        assert_eq!((kept.id.as_str(), kept.removed), ("dead", 7));
        state::recover(&config).unwrap();
        let recorded = history(&config);
        assert_eq!(recorded[0].id, "dead");
        assert!(recorded[0].cancelled);
        assert_eq!(recorded.iter().filter(|r| r.id == "dead").count(), 1);
    }
    fn checkpoint_of(config: &Config) -> PathBuf {
        state::directory(config).join("running.json")
    }

    #[test]
    fn an_interrupted_removal_is_finished_first_despite_looking_freshly_written() {
        let (_temp, config, modules) = fixture();
        let run = interrupt(&config);
        assert!(run.timed_out && run.cancelled);
        assert_eq!(run.removed, 1);
        assert_eq!(run.partial, vec![modules.clone()]);
        assert_eq!(files(&modules), 3);
        let pending = state::interrupted(&config).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].kind, "node-modules");
        // The bug: the unlinks made the broken cache look warm.
        let fresh = measured(&config, now());
        assert!(!fresh.candidates[0].eligible);
        // A manual cleanup with nothing selected still finishes it first.
        let run = manual(&config, &fresh, &idle);
        assert_eq!(run.resumed, vec![modules.clone()], "{:?}", run.details);
        assert_eq!(run.removed, 3);
        assert_eq!(files(&modules), 0);
        assert!(modules.is_dir(), "the cache root itself is kept");
        assert!(modules.parent().unwrap().join("package.json").exists());
        assert!(state::interrupted(&config).unwrap().is_empty());
        let recorded = history(&config);
        assert_eq!(recorded[0].resumed, vec![modules.clone()]);
        assert_eq!(recorded[1].partial, vec![modules]);
    }

    #[test]
    fn resumption_keeps_every_other_guard_and_forgets_changed_caches() {
        // A tool in use defers it; the marker stays and nothing is deleted.
        let (_temp, config, modules) = fixture();
        interrupt(&config);
        let run = manual(&config, &measured(&config, now()), &|_| true);
        assert_eq!(files(&modules), 3);
        assert_eq!(run.skipped, 1);
        assert_eq!(state::interrupted(&config).unwrap().len(), 1);
        // Written after the interruption: no longer ours to finish.
        std::thread::sleep(Duration::from_millis(50));
        fs::write(modules.join("pkg/new.js"), "installed again").unwrap();
        let run = manual(&config, &measured(&config, now()), &idle);
        assert_eq!(run.removed, 0, "{:?}", run.details);
        assert_eq!(files(&modules), 4);
        assert!(state::interrupted(&config).unwrap().is_empty());

        // No longer recognizable as node_modules: forgotten, untouched.
        let (_temp, config, modules) = fixture();
        interrupt(&config);
        fs::remove_file(modules.parent().unwrap().join("package-lock.json")).unwrap();
        let run = manual(&config, &measured(&config, now()), &idle);
        assert_eq!((run.removed, files(&modules)), (0, 3));
        assert!(state::interrupted(&config).unwrap().is_empty());

        // Pinned since: forgotten, untouched.
        let (_temp, mut config, modules) = fixture();
        interrupt(&config);
        config.policy.excluded_projects = vec![modules.parent().unwrap().into()];
        let run = manual(&config, &measured(&config, now()), &idle);
        assert_eq!((run.removed, files(&modules)), (0, 3));
        assert!(state::interrupted(&config).unwrap().is_empty());

        // Replaced by a new directory at the same path: forgotten, untouched.
        let (_temp, config, modules) = fixture();
        interrupt(&config);
        fs::rename(&modules, modules.with_file_name("old")).unwrap();
        fs::create_dir_all(modules.join("pkg")).unwrap();
        fs::write(modules.join("pkg/a.js"), "fresh").unwrap();
        let run = manual(&config, &measured(&config, now()), &idle);
        assert_eq!((run.removed, files(&modules)), (0, 1));
        assert!(state::interrupted(&config).unwrap().is_empty());

        // An unrecordable marker leaves today's behavior: nothing resumes.
        let (_temp, config, modules) = fixture();
        let run = {
            let _full = Full::on(&["resume.json"]);
            interrupt(&config)
        };
        assert!(
            run.details
                .iter()
                .any(|d| d.contains("waits for a later scan"))
        );
        assert!(state::interrupted(&config).unwrap().is_empty());
        manual(&config, &measured(&config, now()), &idle);
        assert_eq!(files(&modules), 3);
    }
}

// The shutdown worker. Uses the last measured plan: revalidation is mandatory;
// shutdown never walks the whole disk, waits on a scan, or widens the measured
// candidates. An attempt that cannot run is recorded so the panel can show it.
pub fn shutdown(config: &Config, seconds: u64) -> Result<Option<Run>> {
    let attempt = || -> Result<Option<Run>> {
        // Off (including an unreadable policy): nothing to do, nothing locked.
        if !state::policy(config, state::Access::Shared).shutdown_enabled {
            return Ok(None);
        }
        let _exclusive = state::lock(config)?;
        let policy = state::policy(config, state::Access::Locked);
        if !policy.shutdown_enabled {
            return Ok(None);
        }
        // An unreadable inventory is set aside and means no inventory: this
        // attempt deletes nothing and is recorded as one that could not run.
        let Some(snapshot) = state::read::<Snapshot>(
            &state::directory(config).join("snapshot.json"),
            state::Access::Locked,
        )?
        else {
            return Ok(None);
        };
        clean_locked(
            config,
            &policy,
            &snapshot,
            "shutdown",
            &AtomicBool::new(false),
            seconds,
            now(),
        )
        .map(Some)
    };
    let result = attempt();
    // Best effort, and only while no other operation owns the history.
    if let Err(error) = &result
        && let Ok(Some(_exclusive)) = state::try_lock(config)
    {
        let at = now();
        let _ = state::record(
            config,
            &Run {
                started_at: at,
                finished_at: at,
                trigger: "shutdown".into(),
                error: format!("{error:#}"),
                ..Default::default()
            },
        );
    }
    result
}

pub fn clean(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: &str,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    let _exclusive = state::lock(config)?;
    clean_locked(config, policy, snapshot, trigger, cancel, seconds, at)
}

// The caller owns the operation lock through cleanup and its follow-up scan.
pub(crate) fn clean_locked(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: &str,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    Cleanup {
        config,
        activity: &scan::active,
        expired: &|deadline| Instant::now() >= deadline,
    }
    .run(policy, snapshot, trigger, cancel, seconds, at)
}

struct Cleanup<'a> {
    config: &'a Config,
    activity: &'a dyn Fn(&str) -> bool,
    // Whether the time budget is spent; tests stop a removal mid-tree.
    expired: &'a dyn Fn(Instant) -> bool,
}
fn note(run: &mut Run, message: String) {
    if run.details.len() < 64 {
        run.details.push(message);
    }
}
fn excluded(policy: &Policy, path: &Path) -> bool {
    policy.excluded_projects.iter().any(|p| path.starts_with(p))
}
// Progress and history are reports, never deletion instructions. Failing to
// write them (a full disk is exactly when cleanup matters) must not stop the
// cleanup or turn its result into an error; the returned run says so.
struct Checkpoint {
    path: PathBuf,
    // False when an earlier run's checkpoint could not be recovered: keep it
    // for a later recovery rather than overwrite or delete it.
    owned: bool,
    failed: bool,
}
impl Checkpoint {
    fn save(&mut self, run: &mut Run) {
        if !self.owned {
            return;
        }
        if let Err(error) = state::save(&self.path, run)
            && !std::mem::replace(&mut self.failed, true)
        {
            eprintln!("storage-daemon: cleanup checkpoint not saved: {error:#}");
            note(run, format!("Progress checkpoint not saved: {error:#}"));
        }
    }
    fn finish(self, config: &Config, run: &mut Run) {
        match state::record(config, run) {
            Ok(()) => {
                if self.owned
                    && let Err(error) = state::remove_if_present(&self.path)
                {
                    // Recovery recognizes the recorded id; no duplicate row.
                    eprintln!("storage-daemon: cleanup checkpoint not removed: {error:#}");
                }
            }
            Err(error) => {
                eprintln!("storage-daemon: cleanup history not saved: {error:#}");
                note(run, format!("History not saved: {error:#}"));
                // Leave the final result for recovery. If even that fails,
                // drop the older progress rather than have recovery report
                // this finished run as interrupted with a lower bound.
                if self.owned && state::save(&self.path, run).is_err() {
                    let _ = state::remove_if_present(&self.path);
                }
            }
        }
    }
}
impl Cleanup<'_> {
    fn run(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: &str,
        cancel: &AtomicBool,
        seconds: u64,
        at: u64,
    ) -> Result<Run> {
        let config = self.config;
        config.validate()?;
        policy.validate()?;
        let mut run = Run {
            id: revision(),
            started_at: at,
            trigger: trigger.into(),
            ..Default::default()
        };
        if trigger == "shutdown" && !policy.shutdown_enabled {
            return Ok(run);
        }
        let deadline = Instant::now() + Duration::from_secs(seconds.min(300));
        let stop = || cancel.load(Ordering::Relaxed) || (self.expired)(deadline);
        // The persisted plan is never permission to expand the displayed selection.
        // Recompute age/budgets, then intersect with the selected eligible paths.
        let checked = replan(snapshot, policy, at, trigger == "shutdown");
        let directory = state::directory(config);
        let mut checkpoint = Checkpoint {
            path: directory.join("running.json"),
            owned: true,
            failed: false,
        };
        if let Err(error) = state::recover(config) {
            checkpoint.owned = false;
            note(
                &mut run,
                format!("An earlier interrupted cleanup is not yet recorded: {error:#}"),
            );
        }
        checkpoint.save(&mut run);
        let mut pending = state::interrupted(config).unwrap_or_else(|error| {
            note(
                &mut run,
                format!("Interrupted cleanups unavailable: {error:#}"),
            );
            vec![]
        });
        let persist = |run: &mut Run, pending: &[Interrupted]| {
            let result = state::save_interrupted(config, pending);
            if let Err(error) = &result {
                note(run, format!("Interrupted cleanups not saved: {error:#}"));
            }
            result.is_ok()
        };
        // Finish what an earlier run left half-deleted before anything else: a
        // partial node_modules or Gradle cache is broken, and the unlinks
        // made it look freshly written, so a scan would protect it as warm.
        let resuming: Vec<PathBuf> = pending.iter().map(|m| m.path.clone()).collect();
        let mut kept = Vec::new();
        for marker in std::mem::take(&mut pending) {
            if stop() {
                run.cancelled = true;
                kept.push(marker);
                continue;
            }
            let shown = marker.path.display().to_string();
            let candidate = Candidate {
                path: marker.path.clone(),
                project: marker.project.clone(),
                kind: marker.kind.clone(),
                bytes: 0,
                newest: 0,
                fingerprint: 0,
                eligible: true,
                protected: false,
                activity_blocked: false,
                reason: String::new(),
            };
            if !allowed(config, &candidate) || excluded(policy, &candidate.path) {
                note(
                    &mut run,
                    format!("{shown}: no longer a recognized, unpinned cache; left as is"),
                );
                continue;
            }
            let before = run.removed;
            match remove(
                config,
                &candidate,
                Expect::Resume(&marker),
                cancel,
                deadline,
                &stop,
                &mut run,
                self.activity,
            ) {
                Ok(removal) if removal.complete => run.resumed.push(marker.path.clone()),
                Ok(removal) => {
                    run.partial.push(marker.path.clone());
                    note(
                        &mut run,
                        format!("{shown}: still partially removed; continuing at the next cleanup"),
                    );
                    kept.push(if removal.changed {
                        Interrupted {
                            at_ns: now_ns(),
                            ..marker
                        }
                    } else {
                        marker
                    });
                }
                Err(error) if error.is::<Stale>() => {
                    note(&mut run, format!("{shown}: {error}; left as is"));
                }
                Err(error) => {
                    run.skipped += 1;
                    if run.removed > before {
                        run.partial.push(marker.path.clone());
                        note(
                            &mut run,
                            format!("{shown}: partially removed, then {error}"),
                        );
                    } else {
                        note(&mut run, format!("{shown}: completion deferred: {error}"));
                        kept.push(marker);
                    }
                }
            }
            run.cancelled |= stop();
        }
        pending = kept;
        if !resuming.is_empty() {
            persist(&mut run, &pending);
            checkpoint.save(&mut run);
        }
        for candidate in &checked.candidates {
            if stop() {
                run.cancelled = true;
                break;
            }
            if !candidate.eligible
                || resuming.contains(&candidate.path)
                || (trigger != "shutdown"
                    && !snapshot
                        .candidates
                        .iter()
                        .any(|c| c.path == candidate.path && c.eligible))
            {
                continue;
            }
            if !allowed(config, candidate) || excluded(policy, &candidate.path) {
                run.skipped += 1;
                note(
                    &mut run,
                    format!("Preserved unrecognized path {}", candidate.path.display()),
                );
                continue;
            }
            let shown = candidate.path.display().to_string();
            let before = run.removed;
            match remove(
                config,
                candidate,
                Expect::Measured(candidate.fingerprint),
                cancel,
                deadline,
                &stop,
                &mut run,
                self.activity,
            ) {
                Ok(removal) if removal.complete || !removal.changed => {}
                Ok(removal) => {
                    run.partial.push(candidate.path.clone());
                    let resumable = pending.len() < 64 && {
                        pending.push(Interrupted {
                            path: candidate.path.clone(),
                            project: candidate.project.clone(),
                            kind: candidate.kind.clone(),
                            dev: removal.root.0,
                            ino: removal.root.1,
                            at_ns: now_ns(),
                        });
                        persist(&mut run, &pending)
                    };
                    let message = if resumable {
                        "it is finished first at the next cleanup"
                    } else {
                        "it waits for a later scan"
                    };
                    note(
                        &mut run,
                        format!("{shown}: partially removed when cleanup stopped; {message}"),
                    );
                }
                Err(error) => {
                    run.skipped += 1;
                    if run.removed > before {
                        // Changed underneath the removal: something is using
                        // it. Never resumed; the next scan measures it again.
                        run.partial.push(candidate.path.clone());
                        note(
                            &mut run,
                            format!("{shown}: partially removed, then {error}"),
                        );
                    } else {
                        note(&mut run, format!("{shown}: {error}"));
                    }
                }
            }
            run.cancelled |= stop();
            checkpoint.save(&mut run);
        }
        run.timed_out = run.cancelled && !cancel.load(Ordering::Relaxed);
        run.finished_at = now();
        checkpoint.finish(config, &mut run);
        Ok(run)
    }
}
