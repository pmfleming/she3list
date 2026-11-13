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

fn remove(
    config: &Config,
    candidate: &Candidate,
    cancel: &AtomicBool,
    deadline: Instant,
    run: &mut Run,
    activity: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let root = directory(&candidate.path)?;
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
    ensure!(
        tree.fingerprint == candidate.fingerprint,
        "Artifact changed since scan"
    );
    ensure!(
        root.metadata()?.ino() == fs::metadata(&candidate.path)?.ino(),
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
    for (path, meta) in &tree.files {
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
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
        if path == &candidate.path || cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            continue;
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
        if meta.ino() == actual.st_ino && meta.dev() == actual.st_dev {
            let _ = rustix::fs::unlinkat(parent, path.file_name().unwrap(), AtFlags::REMOVEDIR);
        }
    }
    Ok(())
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
            policy: Policy::default(),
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

// The shutdown worker. Uses the last measured plan: revalidation is mandatory;
// shutdown never walks the whole disk, waits on a scan, or widens the measured
// candidates. An attempt that cannot run is recorded so the panel can show it.
pub fn shutdown(config: &Config, seconds: u64) -> Result<Option<Run>> {
    let attempt = || -> Result<Option<Run>> {
        let policy = state::policy(config)?;
        if !policy.shutdown_enabled {
            return Ok(None);
        }
        let Some(snapshot) =
            state::load::<Snapshot>(&state::directory(config).join("snapshot.json"))?
        else {
            return Ok(None);
        };
        clean(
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
    }
    .run(policy, snapshot, trigger, cancel, seconds, at)
}

struct Cleanup<'a> {
    config: &'a Config,
    activity: &'a dyn Fn(&str) -> bool,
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
            started_at: at,
            trigger: trigger.into(),
            ..Default::default()
        };
        if trigger == "shutdown" && !policy.shutdown_enabled {
            return Ok(run);
        }
        let deadline = Instant::now() + Duration::from_secs(seconds.min(300));
        // The persisted plan is never permission to expand the displayed selection.
        // Recompute age/budgets, then intersect with the selected eligible paths.
        let checked = replan(snapshot, policy, at, trigger == "shutdown");
        state::save(&state::directory(config).join("running.json"), &run)?;
        for candidate in &checked.candidates {
            if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
                run.cancelled = true;
                break;
            }
            if !candidate.eligible
                || (trigger != "shutdown"
                    && !snapshot
                        .candidates
                        .iter()
                        .any(|c| c.path == candidate.path && c.eligible))
            {
                continue;
            }
            if !allowed(config, candidate)
                || policy
                    .excluded_projects
                    .iter()
                    .any(|p| candidate.path.starts_with(p))
            {
                run.skipped += 1;
                run.details.push(format!(
                    "Preserved unrecognized path {}",
                    candidate.path.display()
                ));
                continue;
            }
            match remove(config, candidate, cancel, deadline, &mut run, self.activity) {
                Ok(()) => {}
                Err(error) => {
                    run.skipped += 1;
                    if run.details.len() < 64 {
                        run.details
                            .push(format!("{}: {error}", candidate.path.display()));
                    }
                }
            }
            run.cancelled |= cancel.load(Ordering::Relaxed) || Instant::now() >= deadline;
            state::save(&state::directory(config).join("running.json"), &run)?;
        }
        run.timed_out = run.cancelled && !cancel.load(Ordering::Relaxed);
        run.finished_at = now();
        state::record(config, &run)?;
        fs::remove_file(state::directory(config).join("running.json"))?;
        Ok(run)
    }
}
