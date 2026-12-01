use crate::model::{
    Candidate, Config, Policy, Snapshot, Usage, has_parent_dir, links_allowed, manifests_refused,
    now, plan, project_kind, revision, stamp, stamp_ns,
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File, Metadata},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_FILES: usize = 2_000_000;
// Fixed cache layouts only. Never SDKs, browser profiles, installed tools or
// vendor rollback generations. Each child directory ages independently.
const SHARED_CACHES: [(&str, &str); 7] = [
    (".npm/_cacache/content-v2/sha512", "node"),
    (".npm/_npx", "node"),
    (".gradle/caches", "gradle"),
    (".cache/pip", "python"),
    (".cache/bun", "node"),
    (".cache/.bun/install/cache", "node"),
    (".cache/ms-playwright", "playwright"),
];
const RQLENS_HELPERS: &str = ".cache/rqlens/helpers";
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
    // Signed timestamps are encoded as their two's-complement u64 bytes.
    fn entry(&mut self, path: &Path, meta: &Metadata) {
        let bytes = path.as_os_str().as_bytes();
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
        self.bytes(&[u8::from(meta.is_dir())]);
        for value in [
            meta.dev().to_le_bytes(),
            meta.ino().to_le_bytes(),
            meta.len().to_le_bytes(),
            meta.mtime().to_le_bytes(),
            meta.mtime_nsec().to_le_bytes(),
            meta.ctime().to_le_bytes(),
            meta.ctime_nsec().to_le_bytes(),
        ] {
            self.bytes(&value);
        }
    }
}
#[derive(Debug, Default)]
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
impl Tree {
    // One measured entry: its last use (`used` is a counted atime, else 0),
    // its last write and its identity.
    fn observe(&mut self, digest: &mut Fingerprint, path: &Path, meta: &Metadata, used: i64) {
        self.newest = self
            .newest
            .max(stamp(meta.mtime().max(meta.ctime()).max(used)));
        self.written = self.written.max(
            stamp_ns(meta.mtime(), meta.mtime_nsec())
                .max(stamp_ns(meta.ctime(), meta.ctime_nsec())),
        );
        digest.entry(path, meta);
    }
}
fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}
pub(crate) fn owned(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.uid() == uid() && !m.file_type().is_symlink())
}
// This user's directories directly inside `path`, sorted.
fn owned_dirs(path: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && owned(p))
        .collect();
    paths.sort();
    paths
}
fn repository(path: &Path) -> bool {
    let marker = path.join(".git");
    marker.is_file() || marker.join("HEAD").is_file()
}
// The nearest checkout strictly above `path`.
fn enclosing_repository(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| repository(p))
}
// Whether Git tracks anything inside `path` in its enclosing checkout.
pub(crate) fn contains_tracked(path: &Path) -> Result<bool> {
    let Some(repo) = enclosing_repository(path) else {
        return Ok(false);
    };
    Ok(tracked(repo)?.iter().any(|p| p.starts_with(path)))
}
fn tracked(root: &Path) -> Result<BTreeSet<PathBuf>> {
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
    Ok(bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| root.join(std::ffi::OsStr::from_bytes(p)))
        .collect())
}
fn profile(path: &Path) -> bool {
    path.join(".cargo-lock").is_file()
        && (path.join("deps").is_dir() || path.join(".fingerprint").is_dir())
}
fn auxiliary(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("doc" | "criterion")
    ) && parent.join(".rustc_info.json").is_file()
        && fs::read_dir(parent).is_ok_and(|entries| entries.flatten().any(|e| profile(&e.path())))
}
fn node_modules(path: &Path) -> bool {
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
fn playwright(path: &Path) -> bool {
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
// Quality-run trees hold preserved review evidence.
fn quality_runs(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "quality-runs")
}
// Playwright keeps .links and its other bookkeeping beside the downloads.
fn shared_cache_entry(family: &str, path: &Path) -> bool {
    family != "playwright" || playwright(path)
}
// A Cargo profile, Cargo doc/criterion output or node_modules owned by this
// user, found while discovering a workspace or helper tree.
fn build_output(path: &Path, category: &str) -> Option<&'static str> {
    if !owned(path) {
        return None;
    }
    if profile(path) {
        return Some(if category == "shared" {
            "cargo-shared"
        } else {
            "cargo"
        });
    }
    if node_modules(path) {
        Some("node-modules")
    } else {
        auxiliary(path).then_some("cargo-aux")
    }
}
// Whether a planned or interrupted candidate is still a cache layout this
// daemon recognizes, at a location where it may exist.
pub(crate) fn recognized(config: &Config, candidate: &Candidate) -> bool {
    let path = &candidate.path;
    if has_parent_dir(path) {
        return false;
    }
    let home = |suffix: &str| config.home.join(suffix);
    let parent_is = |suffix: &str| path.parent() == Some(home(suffix).as_path());
    match candidate.kind.as_str() {
        "logs" => config.in_workspace(path) && completed_logs(path),
        "cargo" => config.in_workspace(path) && profile(path),
        "cargo-aux" => config.in_workspace(path) && auxiliary(path),
        "node-modules" => config.in_workspace(path) && node_modules(path),
        "cargo-shared" => path.starts_with(home(RQLENS_HELPERS)) && profile(path),
        "cargo-registry" => {
            parent_is(".cargo/registry/cache")
                || path.parent().and_then(Path::parent)
                    == Some(home(".cargo/registry/src").as_path())
        }
        kind => {
            SHARED_CACHES
                .iter()
                .any(|(suffix, family)| *family == kind && parent_is(suffix))
                && shared_cache_entry(kind, path)
        }
    }
}
fn lock_file(path: &Path, refusal: &'static str) -> Result<File> {
    let file = File::from(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.uid() == uid(), refusal);
    rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}
fn cargo_lock(profile: &Path) -> Result<File> {
    lock_file(&profile.join(".cargo-lock"), "Unsafe Cargo lock")
}
fn auxiliary_locks(path: &Path) -> Result<Vec<File>> {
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
// The native locks a cache's own tools take. Holding them all proves no build
// or download uses it; cleanup keeps them for the whole removal.
pub(crate) fn native_locks(kind: &str, path: &Path, home: &Path) -> Result<Vec<File>> {
    match kind {
        "cargo" | "cargo-shared" => Ok(vec![cargo_lock(path)?]),
        "cargo-aux" => auxiliary_locks(path),
        "cargo-registry" => [".package-cache", ".package-cache-mutate"]
            .iter()
            .map(|name| lock_file(&home.join(".cargo").join(name), "Unsafe cache lock"))
            .collect(),
        _ => Ok(vec![]),
    }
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
    let completion =
        shelllist_daemon_core::read_bytes_bounded(&path.join(".storage-completed.json"), 4096)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Completion>(&bytes).ok());
    let Some(done) = completion else {
        return false;
    };
    let batch_entry = |entry: std::io::Result<fs::DirEntry>| {
        entry.is_ok_and(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            entry.file_type().is_ok_and(|t| t.is_file())
                && (name == ".storage-completed.json"
                    || name == ".storage.lock"
                    || name.ends_with(".log")
                    || name.ends_with(".jsonl"))
        })
    };
    done.schema_version == 1
        && (1..=now()).contains(&done.completed_at)
        && path.join(".storage.lock").is_file()
        && fs::read_dir(path).is_ok_and(|mut entries| entries.all(batch_entry))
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

// Names a candidate of this kind may not contain.
fn admissible(name: &str, manifests_refused: bool) -> bool {
    name != ".git"
        && !(manifests_refused
            && matches!(
                name,
                "Cargo.toml" | "package.json" | "CMakeLists.txt" | "pyproject.toml"
            ))
}
pub(crate) fn tree(
    path: &Path,
    kind: &str,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Tree> {
    ensure!(
        path.is_absolute() && fs::canonicalize(path)? == path && owned(path),
        "Unsafe artifact path"
    );
    let (manifests, links) = (manifests_refused(kind), links_allowed(kind));
    let device = fs::symlink_metadata(path)?.dev();
    let mut result = Tree::default();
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
        result.observe(&mut digest, &directory, &dm, 0);
        result.dirs.push((directory.clone(), dm));
        let mut entries: Vec<_> = fs::read_dir(&directory)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            ensure!(
                result.files.len() + result.dirs.len() < MAX_FILES,
                "Artifact entry limit exceeded"
            );
            let name = entry.file_name();
            ensure!(
                admissible(&name.to_string_lossy(), manifests),
                "Source or nested repository in artifact"
            );
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            let symlink = meta.file_type().is_symlink();
            ensure!(
                (!symlink || links) && meta.dev() == device && meta.uid() == uid(),
                "Foreign, mounted or symlinked artifact"
            );
            if meta.is_dir() {
                todo.push(path);
                continue;
            }
            ensure!(
                meta.is_file() || (links && symlink),
                "Special file in artifact"
            );
            let counted = meta.is_file() && name != ".storage-completed.json";
            result.observe(
                &mut digest,
                &path,
                &meta,
                if counted { meta.atime() } else { 0 },
            );
            if seen.insert((meta.dev(), meta.ino())) {
                result.bytes += meta.blocks() * 512;
            }
            result.files.push((path, meta));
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
    scanner.workspaces(&config.workspace_roots)?;
    scanner.shared_caches();
    scanner.registry();
    let helpers = config.home.join(RQLENS_HELPERS);
    if helpers.exists() {
        scanner.walk(&helpers, &helpers, "shared", true)?;
    }
    scanner.observe(&config.observation_roots, observation_entries)?;
    let mut result = scanner.finish();
    plan(&mut result, policy, started);
    Ok(result)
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
    fn workspaces(&mut self, roots: &[PathBuf]) -> Result<()> {
        let mut roots = roots.to_vec();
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
                self.error(format!("Skipped unsafe workspace {}", root.display()));
                continue;
            }
            self.walk(&root, &root, "projects", true)?;
        }
        Ok(())
    }
    fn shared_caches(&mut self) {
        for (suffix, family) in SHARED_CACHES {
            let root = self.home.join(suffix);
            for path in owned_dirs(&root) {
                if shared_cache_entry(family, &path) {
                    self.candidate(&path, &root, family);
                }
            }
        }
    }
    // Cargo registry index/source checkouts remain owned by Cargo. Only cached
    // crate archives and extracted crates are reclaimable, under Cargo's locks.
    fn registry(&mut self) {
        let cache = self.home.join(".cargo/registry/cache");
        for index in owned_dirs(&cache) {
            self.candidate(&index, &cache, "cargo-registry");
        }
        let sources = self.home.join(".cargo/registry/src");
        for index in owned_dirs(&sources) {
            for path in owned_dirs(&index) {
                self.candidate(&path, &sources, "cargo-registry");
            }
        }
    }
    // These owners retain deletion policy; this daemon supplies measurement only.
    // Their traversal cannot consume the workspace discovery budget or turn
    // expected private system directories into cleanup inventory failures.
    fn observe(&mut self, roots: &[PathBuf], entries: usize) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        for path in roots.iter().filter(|path| path.exists()) {
            self.observation = Some(path.clone());
            self.count = 0;
            self.entry_limit = entries;
            self.deadline = deadline.min(Instant::now() + Duration::from_secs(5));
            self.walk(path, path, "managed elsewhere", false)?;
        }
        Ok(())
    }
    fn finish(self) -> Snapshot {
        let Self {
            mut result,
            usage,
            partial,
            unreadable,
            ..
        } = self;
        result.usage = usage
            .into_iter()
            .map(|((path, category), bytes)| Usage {
                partial: partial.contains(&path),
                unreadable: unreadable.get(&path).copied().unwrap_or_default(),
                path,
                category,
                bytes,
            })
            .collect();
        result.usage.sort_by_key(|u| std::cmp::Reverse(u.bytes));
        result
    }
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
    fn candidate(&mut self, path: &Path, project: &Path, kind: &str) {
        if self.result.candidates.len() >= 4096 {
            self.error("Candidate limit reached".into());
            return;
        }
        let mut candidate = Candidate {
            path: path.into(),
            project: project.into(),
            kind: kind.into(),
            newest: now(),
            ..Default::default()
        };
        match tree(path, kind, self.cancel, self.deadline) {
            Ok(data) => {
                self.measure(&mut candidate, &data);
                self.hold_back(&mut candidate);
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
    fn measure(&mut self, candidate: &mut Candidate, data: &Tree) {
        candidate.newest = data.newest;
        candidate.fingerprint = data.fingerprint;
        let category = if candidate.project.to_string_lossy().contains("/.cache/")
            || !project_kind(&candidate.kind)
        {
            "shared"
        } else {
            "projects"
        };
        for (path, meta) in data.files.iter().chain(&data.dirs) {
            if !self.seen.contains(&(meta.dev(), meta.ino())) {
                candidate.bytes += meta.blocks() * 512;
            }
            self.bytes(path, &candidate.project, category);
        }
    }
    // Activity holds a candidate back while it lasts; tracked source protects
    // it until a fresh scan.
    fn hold_back(&mut self, candidate: &mut Candidate) {
        let kind = candidate.kind.as_str();
        if native_locks(kind, &candidate.path, &self.home).is_err() {
            candidate.reason = "Active build or unavailable Cargo lock".into();
            candidate.activity_blocked = true;
        }
        if (self.activity)(&candidate.kind) {
            candidate.reason = "Active ecosystem tools".into();
            candidate.activity_blocked = true;
        }
        if self.tracked_inside(&candidate.path) {
            candidate.reason = "Tracked source or unavailable Git inventory".into();
            candidate.protected = true;
        }
    }
    // A real home repository is supported; only its tracked cache paths are
    // protected. An empty .git directory is not a checkout.
    fn tracked_inside(&mut self, path: &Path) -> bool {
        let Some(repo) = enclosing_repository(path) else {
            return false;
        };
        self.tracked
            .entry(repo.into())
            .or_insert_with(|| tracked(repo).ok())
            .as_ref()
            .is_none_or(|files| files.iter().any(|p| p.starts_with(path)))
    }
    fn exhausted(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
            || Instant::now() >= self.deadline
            || self.count >= self.entry_limit
    }
    // Sorted child paths; an unreadable directory has none.
    fn children(&mut self, path: &Path) -> Vec<PathBuf> {
        match fs::read_dir(path) {
            Ok(entries) => {
                let mut children: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                children.sort();
                children
            }
            Err(error) => {
                self.io_error(path, error);
                vec![]
            }
        }
    }
    // An entry on the walked device, else noted and skipped.
    fn metadata(&mut self, path: &Path, device: u64) -> Option<Metadata> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.dev() == device => Some(meta),
            Ok(_) => {
                self.error(format!("Mount excluded: {}", path.display()));
                None
            }
            Err(error) => {
                self.io_error(path, error);
                None
            }
        }
    }
    // Whether a discovered directory became a candidate. Repositories and
    // quality-run trees own what lies below them.
    fn discover(&mut self, path: &Path, owner: &mut PathBuf, category: &str) -> bool {
        if completed_logs(path) {
            self.candidate(path, owner, "logs");
            return true;
        }
        if repository(path) {
            *owner = path.into();
        }
        if let Some(kind) = build_output(path, category) {
            self.candidate(path, owner, kind);
            return true;
        }
        if quality_runs(path) {
            *owner = path.into();
        }
        false
    }
    fn walk(&mut self, root: &Path, owner: &Path, category: &str, discover: bool) -> Result<()> {
        let device = fs::symlink_metadata(root)?.dev();
        let mut todo = vec![(root.to_path_buf(), owner.to_path_buf(), discover)];
        while let Some((path, mut owner, discover)) = todo.pop() {
            if self.exhausted() {
                self.error("Inventory incomplete: cancelled, time or entry budget reached".into());
                return Ok(());
            }
            self.count += 1;
            let Some(meta) = self.metadata(&path, device) else {
                continue;
            };
            let evidence =
                quality_runs(&owner) || (discover && meta.is_dir() && quality_runs(&path));
            let category = if evidence {
                "quality-run evidence (preserved)"
            } else {
                category
            };
            if meta.is_dir() && discover && self.discover(&path, &mut owner, category) {
                continue;
            }
            self.bytes(&path, &owner, category);
            if !meta.is_dir() {
                continue;
            }
            for child in self.children(&path).into_iter().rev() {
                let discover =
                    discover && child.file_name().is_none_or(|n| n != ".git") && owned(&child);
                todo.push((child, owner.clone(), discover));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AtomicBool, Config, Fingerprint, Policy, active, active_in, command_active, fs, scan,
        scan_with_observation_budget,
    };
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
                .args(["--ignored", "--exact", "scan::tests::process_child"])
                .env("STORAGE_ACTIVITY_TEST_CHILD", "1")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let path = format!("/proc/{}/cmdline", child.0.id());
        let ready = (0..100).any(|_| {
            let seen = fs::read(&path).is_ok_and(|cmd| command_active("python", &cmd));
            if !seen {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            seen
        });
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
            "",
        ] {
            for family in ["node", "python", "gradle", "playwright", "cargo"] {
                assert!(!command_active(family, cmd.as_bytes()), "{family}: {cmd:?}");
            }
        }
        for (family, cmd) in [
            ("node", "/usr/bin/node\0app.js"),
            ("node", "/usr/bin/env\0npm"),
            ("node-modules", "bun\0install"),
            (
                "playwright",
                "/home/u/.cache/ms-playwright/chromium-1/chrome",
            ),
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
    #[test]
    fn private_observations_and_their_budget_do_not_obscure_cleanup_inventory() {
        use std::os::unix::fs::PermissionsExt;
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().canonicalize().unwrap();
        let projects = home.join("Projects");
        let profile = projects.join("p/target/debug");
        fs::create_dir_all(profile.join("deps")).unwrap();
        fs::write(profile.join(".cargo-lock"), "").unwrap();
        fs::write(profile.join("deps/data"), "artifact").unwrap();
        let observation = home.join("system");
        let private = observation.join("private");
        fs::create_dir_all(&private).unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o000)).unwrap();
        let c = Config {
            home,
            workspace_roots: vec![projects],
            observation_roots: vec![observation.clone()],
            policy: Policy::default(),
        };
        let usage = |snapshot: &crate::model::Snapshot| {
            let row = snapshot.usage.iter().find(|u| u.path == observation);
            row.map(|u| (u.partial, u.unreadable)).unwrap()
        };
        let result = scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
        assert!(result.complete && result.errors.is_empty());
        assert_eq!(result.candidates.len(), 1);
        if !rustix::process::getuid().is_root() {
            assert_eq!(usage(&result).1, 1);
        }
        let limited =
            scan_with_observation_budget(&c, &c.policy, &AtomicBool::new(false), 1, &active)
                .unwrap();
        assert!(limited.complete && limited.errors.is_empty());
        assert_eq!(limited.candidates.len(), 1);
        assert!(!limited.observation_notes.is_empty());
        assert!(usage(&limited).0);
        fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    }
}
