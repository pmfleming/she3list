// What counts as a reclaimable cache, and whether it is safe to touch now:
// recognized layouts, native locks, tracked source and running tools.
use crate::model::{Candidate, Config, has_parent_dir, now};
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

#[cfg(test)]
mod tests {
    use super::{active, active_in, command_active, fs};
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
