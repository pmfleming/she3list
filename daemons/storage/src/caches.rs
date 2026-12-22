// What counts as a reclaimable cache, and whether it is safe to touch now:
// recognized layouts, native locks, tracked source and running tools.
use crate::{
    model::{AGENT_SCRATCH, Candidate, Config, has_parent_dir, now},
    units::{self, CARGO_INCREMENTAL, CARGO_UNITS},
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

// Fixed cache layouts only. Never SDKs, browser profiles, installed tools or
// vendor rollback generations. Each child directory ages independently.
pub(crate) const SHARED_CACHES: [(&str, &str); 7] = [
    (".npm/_cacache/content-v2/sha512", "node"),
    (".npm/_npx", "node"),
    (".gradle/caches", "gradle"),
    (".cache/pip", "python"),
    (".cache/bun", "node"),
    (".cache/.bun/install/cache", "node"),
    (".cache/ms-playwright", "playwright"),
];
pub(crate) const RQLENS_HELPERS: &str = ".cache/rqlens/helpers";
// Cached crate archives and extracted crates, guarded together by Cargo's two
// package-cache locks.
pub(crate) const CARGO_REGISTRY: &str = "cargo-registry";
pub(crate) fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}
pub(crate) fn owned(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.uid() == uid() && !m.file_type().is_symlink())
}
// This user's directories directly inside `path`, sorted.
pub(crate) fn owned_dirs(path: &Path) -> Vec<PathBuf> {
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
pub(crate) fn repository(path: &Path) -> bool {
    let marker = path.join(".git");
    marker.is_file() || marker.join("HEAD").is_file()
}
// The nearest checkout strictly above `path`.
pub(crate) fn enclosing_repository(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| repository(p))
}
// Whether Git tracks anything inside `path` in its enclosing checkout.
pub(crate) fn contains_tracked(path: &Path) -> Result<bool> {
    let Some(repo) = enclosing_repository(path) else {
        return Ok(false);
    };
    Ok(tracked(repo)?.iter().any(|p| p.starts_with(path)))
}
pub(crate) fn tracked(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut child = ls_files(root)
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
    let status = finished(&mut child, Duration::from_secs(5))?;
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
// `git ls-files -z` for a checkout, with none of the caller's Git
// environment and neither its hooks nor its file monitor.
fn ls_files(root: &Path) -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    command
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
        .stderr(std::process::Stdio::null());
    command
}
// A child's exit status, killing it once `limit` has passed.
fn finished(child: &mut std::process::Child, limit: Duration) -> Result<std::process::ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Ok(child.wait()?);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
// Cargo's own lock files at a profile root, in the order Cargo takes them:
// the build directory's (exclusive), the artifact directory's (shared), then
// the final-artifact lock (exclusive; a check-only profile may not have it).
pub(crate) const CARGO_LOCKS: [&str; 3] =
    [".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"];
// This user's regular file, never a symlink.
fn owned_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.uid() == uid())
}
// This user's directory, never a symlink.
fn owned_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == uid())
}
fn profile(path: &Path) -> bool {
    legacy_profile(path) || combined_profile(path)
}
// Cargo before 1.100: one lock beside deps/ or .fingerprint/.
fn legacy_profile(path: &Path) -> bool {
    owned_file(&path.join(".cargo-lock"))
        && (path.join("deps").is_dir() || path.join(".fingerprint").is_dir())
}
// Cargo 1.100's combined build and artifact directory: no deps/ or
// .fingerprint/; units live in build/<pkg>/<16 hex>/. A directory holding
// only .cargo-build-lock (a split build.build-dir) is measured, never a
// candidate: the artifact directory and its lock are elsewhere.
pub(crate) fn combined_profile(path: &Path) -> bool {
    owned_file(&path.join(".cargo-lock"))
        && owned_file(&path.join(".cargo-build-lock"))
        && (owned_dir(&path.join("incremental")) || unit_found(&path.join("build")))
}
// A bounded probe: recognizing a profile never lists thousands of units.
fn unit_found(build: &Path) -> bool {
    const PROBE: usize = 64;
    let children = |path: &Path| {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .take(PROBE)
            .map(|e| e.path())
    };
    children(build).any(|package| {
        children(&package).any(|unit| unit_hash(&unit) && owned_dir(&unit.join("fingerprint")))
    })
}
// Cargo's unit directory name: sixteen lowercase hex digits.
pub(crate) fn unit_hash(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name.len() == 16
            && name
                .as_bytes()
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    })
}
// Cargo's lock set alone: .cargo-lock, and .cargo-build-lock when present.
// This is what remains of either layout once an interrupted removal has
// emptied build/, deps/ or incremental/.
fn cargo_lock_set(path: &Path) -> bool {
    let build = path.join(".cargo-build-lock");
    owned_file(&path.join(".cargo-lock"))
        && (fs::symlink_metadata(&build).is_err() || owned_file(&build))
}
// Cargo doc/criterion output in a target root beside Cargo profiles. A sibling
// counts by its lock set alone: a profile already emptied by cleanup is still
// where Cargo takes the locks that guard this output.
fn auxiliary(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some("doc" | "criterion")
    ) && parent.join(".rustc_info.json").is_file()
        && fs::read_dir(parent)
            .is_ok_and(|entries| entries.flatten().any(|e| cargo_lock_set(&e.path())))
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
pub(crate) fn quality_runs(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "quality-runs")
}
// Playwright keeps .links and its other bookkeeping beside the downloads.
pub(crate) fn shared_cache_entry(family: &str, path: &Path) -> bool {
    family != "playwright" || playwright(path)
}
// A Cargo profile, Cargo doc/criterion output or node_modules owned by this
// user, found while discovering a workspace or helper tree.
pub(crate) fn build_output(path: &Path, category: &str) -> Option<&'static str> {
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
    recognize(config, candidate, profile)
}
// Whether an interrupted removal may still be finished. A Cargo profile needs
// only its lock set: the removal itself may already have emptied the build/,
// deps/ or incremental/ that recognized it. The caller still requires the
// marker's root identity and every other guard.
pub(crate) fn resumable(config: &Config, candidate: &Candidate) -> bool {
    recognize(config, candidate, cargo_lock_set)
}
fn recognize(config: &Config, candidate: &Candidate, cargo: fn(&Path) -> bool) -> bool {
    let path = &candidate.path;
    if has_parent_dir(path) {
        return false;
    }
    match candidate.kind.as_str() {
        "logs" => config.in_workspace(path) && completed_logs(path),
        "cargo" => config.in_workspace(path) && cargo(path),
        "cargo-aux" => config.in_workspace(path) && auxiliary(path),
        "node-modules" => config.in_workspace(path) && node_modules(path),
        CARGO_UNITS | CARGO_INCREMENTAL => band(config, path, &candidate.kind),
        kind => recognize_at_home(config, kind, path, cargo),
    }
}
// The kinds that live under home rather than in a workspace.
fn recognize_at_home(config: &Config, kind: &str, path: &Path, cargo: fn(&Path) -> bool) -> bool {
    let home = |suffix: &str| config.home.join(suffix);
    let parent_is = |suffix: &str| path.parent() == Some(home(suffix).as_path());
    match kind {
        "cargo-shared" => path.starts_with(home(RQLENS_HELPERS)) && cargo(path),
        AGENT_SCRATCH => {
            (config.agent_scratch.as_deref()).is_some_and(|root| agent_session(root, path))
        }
        CARGO_REGISTRY => {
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
// A band of cold units: the build/ or incremental/ directory of a profile
// recognized where profiles may be, never by its lock set alone (a band is
// never resumed), and build/ only in Cargo 1.100's layout.
fn band(config: &Config, path: &Path, kind: &str) -> bool {
    let Some(profile) = units::profile_of(path, kind) else {
        return false;
    };
    let located =
        config.in_workspace(profile) || profile.starts_with(config.home.join(RQLENS_HELPERS));
    located
        && owned_dir(path)
        && self::profile(profile)
        && (kind != CARGO_UNITS || combined_profile(profile))
}
// An agent session's directory, `<root>/<project slug>/<session id>`: the
// root, the slug and the session each this user's directory and never a
// symlink, and the session named by a canonical (lowercase) UUID. Anything
// else under the root is only measured.
pub(crate) fn agent_session(root: &Path, path: &Path) -> bool {
    let Some(slug) = path.parent() else {
        return false;
    };
    slug.parent() == Some(root)
        && path.file_name().is_some_and(|name| uuid(name.as_bytes()))
        && [root, slug, path].into_iter().all(owned_dir)
}
fn uuid(name: &[u8]) -> bool {
    name.len() == 36
        && name.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
}
// What this user's processes refer to: their command lines, working
// directories and open files, read once from a proc directory.
#[derive(Debug, Default)]
pub(crate) struct Processes {
    commands: Vec<Vec<u8>>,
    paths: Vec<PathBuf>,
    // Something of one of this user's processes could not be read; nothing
    // can then be shown unused.
    unknown: bool,
}
impl Processes {
    pub(crate) fn read(proc: &Path) -> Self {
        let mut processes = Self::default();
        let Ok(entries) = fs::read_dir(proc) else {
            processes.unknown = true;
            return processes;
        };
        let me = std::process::id().to_string();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let pid = name.to_string_lossy();
            let path = entry.path();
            if pid.parse::<u32>().is_err() || pid == me || !owned(&path) {
                continue;
            }
            processes.unknown |= processes.add(&path).is_err();
        }
        processes
    }
    // One process. A process that exited meanwhile is simply gone; anything
    // else that cannot be read is an error, with one exception. The kernel
    // denies a process's working directory and descriptors to a reader with
    // fewer privileges: one holding capabilities this daemon lacks (the user
    // manager, a compositor) or one that made itself non-dumpable (sd-pam).
    // Agent sessions run unprivileged, so such a process is checked by its
    // command line alone (a root-owned one is passed over entirely).
    fn add(&mut self, process: &Path) -> std::io::Result<()> {
        let gone = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        };
        let denied = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::PermissionDenied => Ok(()),
            _ => gone(error),
        };
        match fs::read(process.join("cmdline")) {
            Ok(command) => self.commands.push(command),
            Err(error) => return gone(error),
        }
        match fs::read_link(process.join("cwd")) {
            Ok(cwd) => self.paths.push(cwd),
            Err(error) => denied(error)?,
        }
        let descriptors = match fs::read_dir(process.join("fd")) {
            Ok(descriptors) => descriptors,
            Err(error) => return denied(error),
        };
        for descriptor in descriptors {
            // Listing may be allowed where reading a descriptor is not.
            match fs::read_link(descriptor?.path()) {
                Ok(target) => self.paths.push(target),
                Err(error) => denied(error)?,
            }
        }
        Ok(())
    }
    // Whether a process names the session's id on its command line, or works
    // or holds a file inside its directory. Unknown counts as in use.
    pub(crate) fn using(&self, session: &Path) -> bool {
        let id = session.file_name().map_or(&[][..], |name| name.as_bytes());
        self.unknown
            || id.is_empty()
            || (self.commands.iter()).any(|command| command.windows(id.len()).any(|w| w == id))
            || self.paths.iter().any(|path| path.starts_with(session))
    }
}
// A lock held for a removal, and the path it was opened at.
pub(crate) struct NativeLock {
    path: PathBuf,
    _file: File,
    identity: (u64, u64),
}
impl NativeLock {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    // The locked inode is still the one at its path. A lock file replaced
    // while held would let the tool lock a new inode and run beside us.
    pub(crate) fn in_place(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| (m.dev(), m.ino()) == self.identity)
    }
}
fn lock_file(path: &Path, refusal: &'static str) -> Result<NativeLock> {
    let file = File::from(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.uid() == uid(), refusal);
    rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
    Ok(NativeLock {
        path: path.into(),
        _file: file,
        identity: (meta.dev(), meta.ino()),
    })
}
// Every present Cargo lock of a profile, in Cargo's order, exclusively.
// .cargo-lock is always required. A Cargo that creates a missing lock after
// this still needs .cargo-lock next, and waits for it.
fn cargo_locks(profile: &Path) -> Result<Vec<NativeLock>> {
    CARGO_LOCKS
        .iter()
        .map(|name| profile.join(name))
        .filter(|path| path.ends_with(".cargo-lock") || fs::symlink_metadata(path).is_ok())
        .map(|path| lock_file(&path, "Unsafe Cargo lock"))
        .collect()
}
// Every sibling profile's lock set, and rustdoc's own lock at a doc root.
fn auxiliary_locks(path: &Path) -> Result<Vec<NativeLock>> {
    let mut locks = vec![];
    let mut profiles = 0;
    for entry in fs::read_dir(path.parent().context("Missing Cargo target root")?)? {
        let path = entry?.path();
        // Any sibling Cargo may lock; an unsafe one refuses the removal.
        if fs::symlink_metadata(path.join(".cargo-lock")).is_ok() {
            profiles += 1;
            ensure!(profiles <= 128, "Too many Cargo profile locks");
            locks.extend(cargo_locks(&path)?);
        }
    }
    ensure!(profiles > 0, "Cargo profile locks unavailable");
    let rustdoc = path.join(".lock");
    if fs::symlink_metadata(&rustdoc).is_ok() {
        locks.push(lock_file(&rustdoc, "Unsafe rustdoc lock")?);
    }
    Ok(locks)
}
// The native locks a cache's own tools take. Holding them all proves no build
// or download uses it; cleanup keeps them for the whole removal.
pub(crate) fn native_locks(kind: &str, path: &Path, home: &Path) -> Result<Vec<NativeLock>> {
    match kind {
        "cargo" | "cargo-shared" => cargo_locks(path),
        "cargo-aux" => auxiliary_locks(path),
        CARGO_REGISTRY => [".package-cache", ".package-cache-mutate"]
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
    let Some(executable) = args.first().map(|s| tool_name(s)) else {
        return false;
    };
    let script = args.get(1).map(|s| tool_name(s)).unwrap_or_default();
    match family {
        "playwright" => {
            node_tool(&executable, &script) || args[0].contains("/.cache/ms-playwright/")
        }
        "node" | "node-modules" => node_tool(&executable, &script),
        "gradle" => gradle_tool(&executable, &args),
        "python" => python_tool(&executable, &script, &args),
        _ => false,
    }
}
// A command's name without its directory, a leading dot or Nix's wrapper
// suffix.
fn tool_name(argument: &str) -> String {
    let basename = argument
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim_start_matches('.');
    basename
        .strip_suffix("-wrapped")
        .unwrap_or(basename)
        .to_owned()
}
fn node_tool(executable: &str, script: &str) -> bool {
    matches!(executable, "node" | "nodejs" | "npm" | "npx" | "bun")
        || matches!(script, "npm" | "npx" | "npm-cli.js" | "npx-cli.js")
}
fn gradle_tool(executable: &str, args: &[String]) -> bool {
    let launcher = |s: &String| {
        s.starts_with("org.gradle.")
            || s.contains("/gradle-launcher-")
            || s.contains("/gradle-wrapper.jar")
            || s.starts_with("-didea.platform.prefix=androidstudio")
    };
    matches!(executable, "gradle" | "gradlew" | "studio" | "studio.sh")
        || (executable == "java" && args.iter().skip(1).any(launcher))
}
fn python_tool(executable: &str, script: &str, args: &[String]) -> bool {
    let pip = |s: &str| {
        s == "pip"
            || s.strip_prefix("pip").is_some_and(|v| {
                !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            })
    };
    pip(executable)
        || pip(script)
        || (executable.starts_with("python")
            && args.windows(2).any(|p| p[0] == "-m" && p[1] == "pip"))
}

#[cfg(test)]
mod tests {
    use super::{active, active_in, command_active, fs, lock_file, unit_hash};
    #[test]
    fn a_held_lock_replaced_at_its_path_is_detected() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join(".cargo-lock");
        fs::write(&path, "").unwrap();
        let lock = lock_file(&path, "Unsafe Cargo lock").unwrap();
        assert!(lock.in_place());
        fs::rename(&path, path.with_file_name("old")).unwrap();
        fs::write(&path, "").unwrap();
        assert!(!lock.in_place());
        fs::remove_file(&path).unwrap();
        assert!(!lock.in_place());
    }
    #[test]
    fn only_sixteen_lowercase_hex_digits_name_a_cargo_unit() {
        for (name, unit) in [
            ("0123456789abcdef", true),
            ("0123456789ABCDEF", false),
            ("0123456789abcde", false),
            ("0123456789abcdefa", false),
            ("0123456789abcdeg", false),
        ] {
            assert_eq!(unit_hash(std::path::Path::new(name)), unit, "{name}");
        }
    }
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
                .args(["--ignored", "--exact", "caches::tests::process_child"])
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
}
