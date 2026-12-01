use crate::model::*;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File, Metadata},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) const MAX_FILES: usize = 2_000_000;
// FNV-1a/64 over an explicit byte encoding; never Rust's version-dependent
// Hash implementations. This is a change detector, not an authenticity proof.
struct Fingerprint(u64);
impl Fingerprint {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    fn entry(&mut self, path: &Path, meta: &Metadata) {
        let bytes = path.as_os_str().as_bytes();
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
        self.bytes(&[u8::from(meta.is_dir())]);
        for value in [
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime() as u64,
            meta.mtime_nsec() as u64,
            meta.ctime() as u64,
            meta.ctime_nsec() as u64,
        ] {
            self.bytes(&value.to_le_bytes());
        }
    }
}
#[derive(Debug)]
pub(crate) struct Tree {
    pub files: Vec<(PathBuf, Metadata)>,
    pub dirs: Vec<(PathBuf, Metadata)>,
    pub fingerprint: u64,
    // Last use: the newest mtime/ctime of any entry, or atime of a regular
    // file. Reads move atime (relatime: about daily; noatime: never) without
    // changing ctime, so atime stays out of the fingerprint and out of the
    // per-file identity rechecked before each unlink. Directory atimes are
    // ignored: inventory itself lists directories, which would refresh them.
    // The only file this daemon reads inside a candidate is a log batch's
    // .storage-completed.json, so its atime is ignored too.
    pub newest: u64,
    // The newest mtime/ctime in nanoseconds: the last write, never a read.
    pub written: u64,
    pub bytes: u64,
}
fn written(meta: &Metadata) -> u64 {
    stamp_ns(meta.mtime(), meta.mtime_nsec()).max(stamp_ns(meta.ctime(), meta.ctime_nsec()))
}
pub(crate) fn owned(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.uid() == rustix::process::getuid().as_raw() && !m.file_type().is_symlink())
}
pub fn repository(path: &Path) -> bool {
    let marker = path.join(".git");
    marker.is_file() || marker.join("HEAD").is_file()
}
pub(crate) fn tracked(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let mut child = command
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
        ])
        .arg(root)
        .args(["ls-files", "-z"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("Read tracked source paths")?;
    let stdout = child.stdout.take().context("Git output missing")?;
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        stdout
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("Git reader stopped"))??;
    ensure!(
        status.success() && bytes.len() <= 16 * 1024 * 1024,
        "Cannot establish tracked source ownership"
    );
    use std::os::unix::ffi::OsStrExt;
    Ok(bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| root.join(std::ffi::OsStr::from_bytes(p)))
        .collect())
}
pub(crate) fn profile(path: &Path) -> bool {
    path.join(".cargo-lock").is_file()
        && (path.join("deps").is_dir() || path.join(".fingerprint").is_dir())
}
pub(crate) fn auxiliary(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("doc" | "criterion")
    ) && parent.join(".rustc_info.json").is_file()
        && fs::read_dir(parent).is_ok_and(|entries| entries.flatten().any(|e| profile(&e.path())))
}
pub(crate) fn node_modules(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    path.file_name().is_some_and(|n| n == "node_modules")
        && parent.join("package.json").is_file()
        && [
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "bun.lock",
            "bun.lockb",
        ]
        .iter()
        .any(|p| parent.join(p).is_file())
}
pub(crate) fn playwright(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    [
        "chromium-",
        "chromium_headless_shell-",
        "firefox-",
        "webkit-",
        "ffmpeg-",
    ]
    .iter()
    .any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    })
}
pub(crate) fn cargo_cache_locks(home: &Path) -> Result<Vec<File>> {
    [".package-cache", ".package-cache-mutate"]
        .iter()
        .map(|name| lock_file(&home.join(".cargo").join(name)))
        .collect()
}
fn lock_file(path: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.uid() == rustix::process::getuid().as_raw(),
        "Unsafe cache lock"
    );
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}
pub(crate) fn auxiliary_locks(path: &Path) -> Result<Vec<File>> {
    let mut locks = vec![];
    for entry in fs::read_dir(path.parent().context("Missing Cargo target root")?)? {
        let path = entry?.path();
        if profile(&path) {
            ensure!(locks.len() < 128, "Too many Cargo profile locks");
            locks.push(cargo_lock(&path)?);
        }
    }
    ensure!(!locks.is_empty(), "Cargo profile locks unavailable");
    Ok(locks)
}
// Only producer-declared completed log batches qualify. Arbitrary .log files,
// review evidence and worktrees remain measurement-only.
pub(crate) fn completed_logs(path: &Path) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Completion {
        schema_version: u32,
        completed_at: u64,
    }
    let Ok(Some(bytes)) =
        shelllist_daemon_core::read_bytes_bounded(&path.join(".storage-completed.json"), 4096)
    else {
        return false;
    };
    let Ok(done) = serde_json::from_slice::<Completion>(&bytes) else {
        return false;
    };
    if done.schema_version != 1
        || done.completed_at == 0
        || done.completed_at > now()
        || !path.join(".storage.lock").is_file()
    {
        return false;
    }
    let Ok(mut entries) = fs::read_dir(path) else {
        return false;
    };
    entries.all(|entry| {
        entry.is_ok_and(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            entry.file_type().is_ok_and(|t| t.is_file())
                && (name == ".storage-completed.json"
                    || name == ".storage.lock"
                    || name.ends_with(".log")
                    || name.ends_with(".jsonl"))
        })
    })
}
pub(crate) fn cargo_lock(path: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path.join(".cargo-lock"))?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.uid() == rustix::process::getuid().as_raw(),
        "Unsafe Cargo lock"
    );
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}
pub(crate) fn active(family: &str) -> bool {
    active_in(family, Path::new("/proc"))
}
pub(crate) fn active_in(family: &str, proc: &Path) -> bool {
    if !matches!(
        family,
        "node" | "node-modules" | "gradle" | "python" | "playwright"
    ) {
        return false;
    }
    let Ok(entries) = fs::read_dir(proc) else {
        return true;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().parse::<u32>().is_err() || !owned(&path) {
            continue;
        }
        let cmd = match fs::read(path.join("cmdline")) {
            Ok(cmd) => cmd,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        if command_active(family, &cmd) {
            return true;
        }
    }
    false
}

fn command_active(family: &str, command: &[u8]) -> bool {
    let args: Vec<_> = command
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_lowercase())
        .collect();
    let name = |s: &str| {
        let basename = s
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .trim_start_matches('.');
        basename
            .strip_suffix("-wrapped")
            .unwrap_or(basename)
            .to_owned()
    };
    let Some(executable) = args.first().map(|s| name(s)) else {
        return false;
    };
    let script = args.get(1).map(|s| name(s)).unwrap_or_default();
    let pip = |s: &str| {
        s == "pip"
            || s.strip_prefix("pip").is_some_and(|v| {
                !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
    };
    match family {
        "playwright" => {
            command_active("node", command)
                || args
                    .first()
                    .is_some_and(|s| s.contains("/.cache/ms-playwright/"))
        }
        "node" | "node-modules" => {
            matches!(
                executable.as_str(),
                "node" | "nodejs" | "npm" | "npx" | "bun"
            ) || matches!(script.as_str(), "npm" | "npx" | "npm-cli.js" | "npx-cli.js")
        }
        "gradle" => {
            matches!(
                executable.as_str(),
                "gradle" | "gradlew" | "studio" | "studio.sh"
            ) || (executable == "java"
                && args.iter().skip(1).any(|s| {
                    s.starts_with("org.gradle.")
                        || s.contains("/gradle-launcher-")
                        || s.contains("/gradle-wrapper.jar")
                        || s.starts_with("-didea.platform.prefix=androidstudio")
                }))
        }
        "python" => {
            pip(&executable)
                || pip(&script)
                || (executable.starts_with("python")
                    && args.windows(2).any(|p| p[0] == "-m" && p[1] == "pip"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod activity_tests {
    use super::{active, active_in, command_active};
    #[test]
    fn real_same_user_process_is_observed_and_missing_proc_is_conservative() {
        use std::os::unix::process::CommandExt;
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let child = Child(
            std::process::Command::new(std::env::current_exe().unwrap())
                .arg0("pip3")
                .args([
                    "--ignored",
                    "--exact",
                    "scan::activity_tests::process_child",
                ])
                .env("STORAGE_ACTIVITY_TEST_CHILD", "1")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let path = format!("/proc/{}/cmdline", child.0.id());
        let mut ready = false;
        for _ in 0..100 {
            if std::fs::read(&path).is_ok_and(|cmd| command_active("python", &cmd)) {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(ready);
        assert!(active("python"));
        assert!(active_in(
            "python",
            std::path::Path::new("/nonexistent-storage-proc")
        ));
    }
    #[test]
    #[ignore = "invoked with pip argv0 by real_same_user_process_is_observed_and_missing_proc_is_conservative"]
    fn process_child() {
        if std::env::var_os("STORAGE_ACTIVITY_TEST_CHILD").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
    }
    #[test]
    fn tool_identity_does_not_confuse_unrelated_services_with_cache_writers() {
        for cmd in [
            "pipewire",
            "pipewire-pulse",
            "python3\0server.py",
            "java\0-jar\0server.jar",
            "node-exporter",
            "bun-service",
        ] {
            for family in ["node", "python", "gradle"] {
                assert!(!command_active(family, cmd.as_bytes()), "{family}: {cmd:?}");
            }
        }
        for (family, cmd) in [
            ("node", "/usr/bin/node\0app.js"),
            ("node", "/usr/bin/env\0npm"),
            ("python", "pip3.13\0install"),
            ("python", "python3\0-m\0pip\0install"),
            ("python", "python3\0/nix/store/example/bin/.pip3-wrapped"),
            ("gradle", "/nix/store/example/bin/.gradle-wrapped\0build"),
            (
                "gradle",
                "java\0-Xmx1G\0org.gradle.launcher.daemon.bootstrap.GradleDaemon",
            ),
            ("gradle", "gradlew\0build"),
            ("gradle", "studio.sh"),
        ] {
            assert!(command_active(family, cmd.as_bytes()), "{cmd:?}");
        }
    }
}

#[cfg(test)]
mod fingerprint_tests {
    use super::Fingerprint;
    #[test]
    fn fnv1a_vectors_stay_fixed_across_toolchains() {
        let mut digest = Fingerprint::new();
        assert_eq!(digest.0, 0xcbf29ce484222325);
        digest.bytes(b"hello");
        assert_eq!(digest.0, 0xa430d84680aabd0b);
        let mut split = Fingerprint::new();
        split.bytes(b"he");
        split.bytes(b"llo");
        assert_eq!(split.0, digest.0);
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn private_observations_and_their_budget_do_not_obscure_cleanup_inventory() {
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().canonicalize().unwrap();
        let projects = home.join("Projects");
        let profile = projects.join("p/target/debug");
        fs::create_dir_all(profile.join("deps")).unwrap();
        fs::write(profile.join(".cargo-lock"), "").unwrap();
        fs::write(profile.join("deps/data"), "artifact").unwrap();
        let observation = home.join("system");
        fs::create_dir_all(observation.join("private")).unwrap();
        fs::set_permissions(
            observation.join("private"),
            fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        let c = Config {
            home,
            workspace_roots: vec![projects],
            observation_roots: vec![observation.clone()],
            policy: Policy::default(),
        };
        let result = scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
        assert!(result.complete);
        assert!(result.errors.is_empty());
        assert_eq!(result.candidates.len(), 1);
        if !rustix::process::getuid().is_root() {
            assert_eq!(
                result
                    .usage
                    .iter()
                    .find(|u| u.path == observation)
                    .unwrap()
                    .unreadable,
                1
            );
        }
        let limited =
            scan_with_observation_budget(&c, &c.policy, &AtomicBool::new(false), 1, &active)
                .unwrap();
        assert!(limited.complete);
        assert!(limited.errors.is_empty());
        assert_eq!(limited.candidates.len(), 1);
        assert!(!limited.observation_notes.is_empty());
        assert!(
            limited
                .usage
                .iter()
                .find(|u| u.path == observation)
                .unwrap()
                .partial
        );
        fs::set_permissions(
            observation.join("private"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
}

pub(crate) fn tree(
    path: &Path,
    manifests: bool,
    links: bool,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Tree> {
    ensure!(
        path.is_absolute() && fs::canonicalize(path)? == path && owned(path),
        "Unsafe artifact path"
    );
    let device = fs::symlink_metadata(path)?.dev();
    let mut result = Tree {
        files: vec![],
        dirs: vec![],
        fingerprint: 0,
        newest: 0,
        written: 0,
        bytes: 0,
    };
    let mut todo = vec![path.to_owned()];
    let mut seen = HashSet::new();
    let mut digest = Fingerprint::new();
    while let Some(directory) = todo.pop() {
        ensure!(
            !cancel.load(Ordering::Relaxed) && Instant::now() < deadline,
            "Scan interrupted"
        );
        let dm = fs::symlink_metadata(&directory)?;
        ensure!(
            dm.is_dir() && !dm.file_type().is_symlink() && dm.dev() == device && owned(&directory),
            "Unsafe artifact directory"
        );
        result.newest = result.newest.max(dm.mtime().max(dm.ctime()).max(0) as u64);
        result.written = result.written.max(written(&dm));
        digest.entry(&directory, &dm);
        result.dirs.push((directory.clone(), dm));
        let mut entries: Vec<_> = fs::read_dir(&directory)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            ensure!(
                result.files.len() + result.dirs.len() < MAX_FILES,
                "Artifact entry limit exceeded"
            );
            let name = entry.file_name();
            let name = name.to_string_lossy();
            ensure!(
                name != ".git"
                    && !(manifests
                        && matches!(
                            &*name,
                            "Cargo.toml" | "package.json" | "CMakeLists.txt" | "pyproject.toml"
                        )),
                "Source or nested repository in artifact"
            );
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                (!meta.file_type().is_symlink() || links)
                    && meta.dev() == device
                    && meta.uid() == rustix::process::getuid().as_raw(),
                "Foreign, mounted or symlinked artifact"
            );
            if meta.is_dir() {
                todo.push(path);
            } else {
                ensure!(
                    meta.is_file() || (links && meta.file_type().is_symlink()),
                    "Special file in artifact"
                );
                let used = if meta.is_file() && name != ".storage-completed.json" {
                    meta.atime()
                } else {
                    0
                };
                result.newest = result
                    .newest
                    .max(meta.mtime().max(meta.ctime()).max(used).max(0) as u64);
                result.written = result.written.max(written(&meta));
                digest.entry(&path, &meta);
                if seen.insert((meta.dev(), meta.ino())) {
                    result.bytes += meta.blocks() * 512;
                }
                result.files.push((path, meta));
            }
        }
    }
    result.fingerprint = digest.0;
    Ok(result)
}

pub fn scan(config: &Config, policy: &Policy, cancel: &AtomicBool) -> Result<Snapshot> {
    scan_with_activity(config, policy, cancel, &active)
}

pub(crate) fn scan_with_activity(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    activity: &dyn Fn(&str) -> bool,
) -> Result<Snapshot> {
    scan_with_observation_budget(config, policy, cancel, 100_000, activity)
}

fn scan_with_observation_budget(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    observation_entries: usize,
    activity: &dyn Fn(&str) -> bool,
) -> Result<Snapshot> {
    config.validate()?;
    let started = now();
    let disk = rustix::fs::statvfs(&config.home)?;
    let mut scanner = Scanner {
        result: Snapshot {
            revision: revision(),
            scanned_at: started,
            complete: true,
            filesystem_total: disk.f_blocks * disk.f_frsize,
            filesystem_available: disk.f_bavail * disk.f_frsize,
            ..Default::default()
        },
        seen: HashSet::new(),
        usage: BTreeMap::new(),
        cancel,
        deadline: Instant::now() + Duration::from_secs(300),
        count: 0,
        tracked: BTreeMap::new(),
        home: config.home.clone(),
        observation: None,
        partial: BTreeSet::new(),
        unreadable: BTreeMap::new(),
        entry_limit: 5_000_000,
        activity,
    };
    let mut roots = config.workspace_roots.clone();
    roots.sort();
    roots.dedup();
    let mut visited = Vec::<PathBuf>::new();
    for root in roots {
        if visited.iter().any(|p| root.starts_with(p)) {
            continue;
        }
        visited.push(root.clone());
        if !root.exists() {
            continue;
        }
        if fs::canonicalize(&root)? != root || !owned(&root) {
            scanner.error(format!("Skipped unsafe workspace {}", root.display()));
            continue;
        }
        scanner.walk(&root, &root, "projects", true)?;
    }
    // Fixed cache layouts only. Never SDKs, browser profiles, installed tools or
    // vendor rollback generations. Split caches into independently ageing units.
    for (suffix, family) in [
        (".npm/_cacache/content-v2/sha512", "node"),
        (".npm/_npx", "node"),
        (".gradle/caches", "gradle"),
        (".cache/pip", "python"),
        (".cache/bun", "node"),
        (".cache/.bun/install/cache", "node"),
        (".cache/ms-playwright", "playwright"),
    ] {
        let root = config.home.join(suffix);
        if let Ok(entries) = fs::read_dir(&root) {
            let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if !path.is_dir() || !owned(&path) {
                    continue;
                }
                if family == "playwright" && !playwright(&path) {
                    continue;
                }
                scanner.candidate(&path, &root, family, false);
            }
        }
    }
    // Cargo registry index/source checkouts remain owned by Cargo. Only cached
    // crate archives and extracted crates are reclaimable, under Cargo's locks.
    for suffix in [".cargo/registry/cache", ".cargo/registry/src"] {
        let root = config.home.join(suffix);
        if let Ok(indices) = fs::read_dir(&root) {
            for index in indices
                .flatten()
                .map(|e| e.path())
                .filter(|p| owned(p) && p.is_dir())
            {
                if suffix.ends_with("cache") {
                    scanner.candidate(&index, &root, "cargo-registry", false);
                } else if let Ok(crates) = fs::read_dir(&index) {
                    for path in crates
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| owned(p) && p.is_dir())
                    {
                        scanner.candidate(&path, &root, "cargo-registry", false);
                    }
                }
            }
        }
    }
    let helpers = config.home.join(".cache/rqlens/helpers");
    if helpers.exists() {
        scanner.walk(&helpers, &helpers, "shared", true)?;
    }
    // These owners retain deletion policy; this daemon supplies measurement only.
    // Their traversal cannot consume the workspace discovery budget or turn
    // expected private system directories into cleanup inventory failures.
    let observation_deadline = Instant::now() + Duration::from_secs(30);
    for path in &config.observation_roots {
        if path.exists() {
            scanner.observation = Some(path.clone());
            scanner.count = 0;
            scanner.entry_limit = observation_entries;
            scanner.deadline = observation_deadline.min(Instant::now() + Duration::from_secs(5));
            scanner.walk(path, path, "managed elsewhere", false)?;
        }
    }
    scanner.result.usage = scanner
        .usage
        .into_iter()
        .map(|((path, category), bytes)| Usage {
            partial: scanner.partial.contains(&path),
            unreadable: scanner.unreadable.get(&path).copied().unwrap_or_default(),
            path,
            category,
            bytes,
        })
        .collect();
    scanner
        .result
        .usage
        .sort_by_key(|b| std::cmp::Reverse(b.bytes));
    plan(&mut scanner.result, policy, started);
    Ok(scanner.result)
}

struct Scanner<'a> {
    result: Snapshot,
    seen: HashSet<(u64, u64)>,
    usage: BTreeMap<(PathBuf, String), u64>,
    cancel: &'a AtomicBool,
    deadline: Instant,
    count: usize,
    tracked: BTreeMap<PathBuf, Option<BTreeSet<PathBuf>>>,
    home: PathBuf,
    observation: Option<PathBuf>,
    partial: BTreeSet<PathBuf>,
    unreadable: BTreeMap<PathBuf, usize>,
    entry_limit: usize,
    activity: &'a dyn Fn(&str) -> bool,
}
impl Scanner<'_> {
    fn error(&mut self, message: String) {
        if let Some(root) = &self.observation {
            self.partial.insert(root.clone());
            if self.result.observation_notes.len() < 16 {
                self.result.observation_notes.push(message);
            }
            return;
        }
        self.result.complete = false;
        if self.result.errors.len() < 64 {
            self.result.errors.push(message);
        }
    }
    fn io_error(&mut self, path: &Path, error: std::io::Error) {
        if error.kind() == std::io::ErrorKind::PermissionDenied
            && let Some(root) = &self.observation
        {
            self.partial.insert(root.clone());
            *self.unreadable.entry(root.clone()).or_default() += 1;
        } else {
            self.error(format!("{}: {error}", path.display()));
        }
    }
    fn bytes(&mut self, path: &Path, owner: &Path, category: &str) {
        if let Ok(meta) = fs::symlink_metadata(path)
            && self.seen.insert((meta.dev(), meta.ino()))
        {
            *self
                .usage
                .entry((owner.into(), category.into()))
                .or_default() += meta.blocks() * 512;
        }
    }
    fn candidate(&mut self, path: &Path, project: &Path, kind: &str, source_guard: bool) {
        if self.result.candidates.len() >= 4096 {
            self.error("Candidate limit reached".into());
            return;
        }
        let links = matches!(kind, "node" | "node-modules" | "playwright");
        let data = tree(path, source_guard, links, self.cancel, self.deadline);
        let mut candidate = Candidate {
            path: path.into(),
            project: project.into(),
            kind: kind.into(),
            bytes: 0,
            newest: now(),
            fingerprint: 0,
            eligible: false,
            protected: false,
            activity_blocked: false,
            reason: String::new(),
        };
        match data {
            Ok(data) => {
                candidate.newest = data.newest;
                candidate.fingerprint = data.fingerprint;
                let category =
                    if project.to_string_lossy().contains("/.cache/") || !project_kind(kind) {
                        "shared"
                    } else {
                        "projects"
                    };
                for (p, meta) in data.files.iter().chain(&data.dirs) {
                    if !self.seen.contains(&(meta.dev(), meta.ino())) {
                        candidate.bytes += meta.blocks() * 512;
                    }
                    self.bytes(p, project, category);
                }
                let locks_available = match kind {
                    "cargo" | "cargo-shared" => cargo_lock(path).map(|_| ()),
                    "cargo-aux" => auxiliary_locks(path).map(|_| ()),
                    "cargo-registry" => cargo_cache_locks(&self.home).map(|_| ()),
                    _ => Ok(()),
                };
                if locks_available.is_err() {
                    candidate.reason = "Active build or unavailable Cargo lock".into();
                    candidate.activity_blocked = true;
                }
                if (self.activity)(kind) {
                    candidate.reason = "Active ecosystem tools".into();
                    candidate.activity_blocked = true;
                }
                // A real home repository is supported; only its tracked cache
                // paths are protected. An empty .git directory is not a checkout.
                if let Some(repo) = path.ancestors().skip(1).find(|p| repository(p)) {
                    let files = self
                        .tracked
                        .entry(repo.into())
                        .or_insert_with(|| tracked(repo).ok());
                    if files
                        .as_ref()
                        .is_none_or(|files| files.iter().any(|p| p.starts_with(path)))
                    {
                        candidate.reason = "Tracked source or unavailable Git inventory".into();
                        candidate.protected = true;
                    }
                }
            }
            Err(error) => {
                candidate.reason = error.to_string();
                candidate.protected = true;
                self.error(format!("{}: {error}", path.display()));
                let _ = self.walk(path, project, "preserved", false);
            }
        }
        self.result.candidates.push(candidate);
    }
    fn walk(&mut self, root: &Path, owner: &Path, category: &str, discover: bool) -> Result<()> {
        let mut todo = vec![(root.to_path_buf(), owner.to_path_buf(), discover)];
        let device = fs::symlink_metadata(root)?.dev();
        while let Some((path, mut owner, discover)) = todo.pop() {
            if self.cancel.load(Ordering::Relaxed)
                || Instant::now() >= self.deadline
                || self.count >= self.entry_limit
            {
                self.error("Inventory incomplete: cancelled, time or entry budget reached".into());
                return Ok(());
            }
            self.count += 1;
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    self.io_error(&path, e);
                    continue;
                }
            };
            if meta.dev() != device {
                self.error(format!("Mount excluded: {}", path.display()));
                continue;
            }
            let category = if owner.file_name().is_some_and(|n| n == "quality-runs")
                || (discover
                    && meta.is_dir()
                    && path.file_name().is_some_and(|n| n == "quality-runs"))
            {
                "quality-run evidence (preserved)"
            } else {
                category
            };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                if discover && completed_logs(&path) {
                    self.candidate(&path, &owner, "logs", true);
                    continue;
                }
                if discover && repository(&path) {
                    owner = path.clone();
                }
                if discover && owned(&path) && profile(&path) {
                    self.candidate(
                        &path,
                        &owner,
                        if category == "shared" {
                            "cargo-shared"
                        } else {
                            "cargo"
                        },
                        true,
                    );
                    continue;
                }
                if discover && owned(&path) && (auxiliary(&path) || node_modules(&path)) {
                    let node = node_modules(&path);
                    self.candidate(
                        &path,
                        &owner,
                        if node { "node-modules" } else { "cargo-aux" },
                        !node,
                    );
                    continue;
                }
                if discover && path.file_name().is_some_and(|n| n == "quality-runs") {
                    owner = path.clone();
                }
                self.bytes(&path, &owner, category);
                match fs::read_dir(&path) {
                    Ok(entries) => {
                        let mut children: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                        children.sort();
                        for child in children.into_iter().rev() {
                            let discover = discover
                                && child.file_name().is_none_or(|n| n != ".git")
                                && owned(&child);
                            todo.push((child, owner.clone(), discover));
                        }
                    }
                    Err(e) => self.io_error(&path, e),
                }
            } else {
                self.bytes(&path, &owner, category);
            }
        }
        Ok(())
    }
}
