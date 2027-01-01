// What the daemon keeps: files of JSON that nobody but this daemon reads, until they are
// in the store. The configuration is JSON too, because Nix writes it.
use crate::{
    model::{
        Config, Interrupted, Policy, Report as _, Run, Snapshot, attended_only, now, now_ms, valid,
    },
    units::Membership,
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags};
use shelllist_daemon_core::{AtomicFilePolicy, read_bytes_bounded, write_bytes_atomic};
use std::{
    fs::{self, File},
    os::unix::fs::{DirBuilderExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

pub const SNAPSHOT: &str = "snapshot.json";
pub const HISTORY: &str = "history.json";
// How many runs the history has at most.
pub(crate) const RUNS: usize = 50;
const POLICY: &str = "policy.json";
const RUNNING: &str = "running.json";
const RESUME: &str = "resume.json";
const QUIET: &str = "quiet.json";
// Which units each band of the saved snapshot holds; no method answers with it.
const UNITS: &str = "units.json";

// An empty file that tells the folder of this daemon from one of the daemon before the
// socket, which had files of the same names.
const MARK: &str = "generation-2";
const LOCK: &str = "operation.lock";

// Not the `storage-daemon` beside it, which is from before the socket. That one
// stays as it is, and nothing reads it: no deletion may rest on a switch that was
// turned on for the older daemon. It is refused too where the configuration names it.
pub fn directory(config: &Config) -> PathBuf {
    match &config.state_directory {
        Some(path) => path.clone(),
        None => config.home.join(".local/state/she3list-storage"),
    }
}
pub fn file(config: &Config, name: &str) -> PathBuf {
    directory(config).join(name)
}
// Configuration is administrator-owned and, on NixOS, /etc/<name> is always a
// symlink into /etc/static. Follow it, unlike private state files, which keep
// the no-follow reader.
pub fn load_config(path: &Path) -> Result<Config> {
    use std::io::Read;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| anyhow::anyhow!("Storage configuration {}: {error}", path.display()))?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "Storage configuration exceeds limit"
    );
    let config: Config = serde_json::from_slice(&bytes)?;
    config.validate()?;
    Ok(config)
}
// The one daemon that reads and writes the state, for as long as this is held. A
// second one could plan from files that the first is replacing, or finish a
// removal that is still going on. Nothing is deleted without it: see `Cleanup`.
#[must_use = "another daemon may take the state once this is dropped"]
#[derive(Debug)]
pub struct Owner {
    config: Config,
    _lock: File,
}
impl Owner {
    // Whose state it is, and where that is.
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }
    // For tests, which change the configuration from one cleanup to the next.
    #[cfg(test)]
    pub(crate) fn assumed(config: &Config) -> Self {
        Self {
            config: config.clone(),
            _lock: File::open("/dev/null").unwrap(),
        }
    }
}
pub(crate) fn own(config: Config) -> Result<Owner> {
    let path = directory(&config);
    claim(&path)?;
    let file = File::from(rustix::fs::open(
        path.join(LOCK),
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive)
        .with_context(|| format!("Another storage daemon has {}", path.display()))?;
    Ok(Owner {
        config,
        _lock: file,
    })
}
// Takes a folder that has the mark or has nothing in it. Any other one is left as it is.
fn claim(path: &Path) -> Result<()> {
    let strange = match fs::read_dir(path) {
        Ok(entries) => {
            let names = entries.map(|entry| entry.map(|it| it.file_name()));
            let names = names.collect::<std::io::Result<Vec<_>>>()?;
            !names.iter().any(|name| name == MARK) && names.iter().any(|name| name != LOCK)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| path.display().to_string()),
    };
    ensure!(
        !strange,
        "{} is not of this daemon: it has files and no `{MARK}`. Nothing of it was read or \
         changed. Name another `state_directory`, or none",
        path.display()
    );
    private_directory(path)?;
    mark(path)
}
fn mark(path: &Path) -> Result<()> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::open(path.join(MARK), flags, Mode::RUSR | Mode::WUSR)?;
    Ok(())
}
pub fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    read_bytes_bounded(path, 16 * 1024 * 1024)?
        .map(|bytes| Ok(serde_json::from_slice(&bytes)?))
        .transpose()
}
// A state file that could not be used. It has been renamed to
// `<name>.unreadable-<unix-ms>` and kept; the caller continues from defaults.
#[derive(Debug)]
pub struct Unreadable(String);
impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unreadable {}
// Persisted state is this daemon's own cache of measurements and choices. One
// bad file (corrupt, foreign, from a newer version) must not stop the daemon or
// its cleanups for good: it is set aside, logged, and treated as absent.
pub fn read<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> std::result::Result<Option<T>, Unreadable> {
    load(path).map_err(|error| quarantine(path, &error))
}
// The persisted value, or None when it is absent or unreadable.
fn read_or_none<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    read(path).ok().flatten()
}
pub fn snapshot(config: &Config) -> Option<Snapshot> {
    read_or_none(&file(config, SNAPSHOT))
}
// A snapshot, after the unit membership of the scan that measured it. The
// membership goes first and names its scan: a snapshot that is not saved
// leaves the previous one, whose bands then find no membership of theirs and
// are not removed. An unsaved membership does the same and does not stop the
// inventory. A snapshot replanned from disk carries no membership and keeps
// the saved one.
pub fn save_snapshot(config: &Config, snapshot: &Snapshot) -> Result<()> {
    if let Some(membership) = &snapshot.membership {
        let path = file(config, UNITS);
        let saved = if membership.bands.is_empty() {
            remove_if_present(&path)
        } else {
            save(&path, membership)
        };
        if let Err(error) = saved {
            tracing::error!("unit membership not saved: {error:#}");
            let _ = remove_if_present(&path);
        }
    }
    save(&file(config, SNAPSHOT), snapshot)
}
// The saved unit membership, when it belongs to the scan `revision` names. An
// unreadable one is set aside, and its bands wait for the next scan.
pub(crate) fn membership(config: &Config, revision: &str) -> Option<Membership> {
    read_or_none::<Membership>(&file(config, UNITS))
        .filter(|membership| membership.revision == revision)
}
pub fn history(config: &Config) -> Vec<Run> {
    read_or_none(&file(config, HISTORY)).unwrap_or_default()
}
// Since when the daemon begins nothing by itself, for a while, if it was told so.
pub(crate) fn quiet_since(config: &Config) -> Option<u64> {
    read_or_none(&file(config, QUIET))
}
pub(crate) fn save_quiet_since(config: &Config, at: u64) -> Result<()> {
    save(&file(config, QUIET), &at)
}
fn quarantine(path: &Path, error: &anyhow::Error) -> Unreadable {
    let shown = path.display();
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".unreadable-{}", now_ms()));
    let aside = path.with_file_name(name);
    let message = match fs::rename(path, &aside) {
        Ok(()) => format!(
            "{shown} unreadable ({error:#}); kept as {}, using defaults",
            aside.display()
        ),
        Err(rename) => format!("{shown} unreadable ({error:#}); not set aside: {rename}"),
    };
    tracing::error!("{message}");
    Unreadable(message)
}
#[cfg(test)]
thread_local! {
    // State file names whose writes fail with ENOSPC on this test thread.
    pub(crate) static FULL: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
fn private_directory(path: &Path) -> Result<()> {
    let new = fs::symlink_metadata(path).is_err();
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(path)?;
    ensure!(fs::canonicalize(path)? == path, "Symlinked state directory");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    if new { mark(path) } else { Ok(()) }
}
pub fn save<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    #[cfg(test)]
    if FULL.with_borrow(|names| {
        names
            .iter()
            .any(|name| path.file_name().is_some_and(|n| n == *name))
    }) {
        return Err(std::io::Error::from_raw_os_error(28).into());
    }
    private_directory(path.parent().context("State file without a directory")?)?;
    let data = serde_json::to_vec(value)?;
    ensure!(
        data.len() <= 16 * 1024 * 1024,
        "Storage state exceeds limit"
    );
    write_bytes_atomic(path, &data, AtomicFilePolicy::PRIVATE)?;
    Ok(())
}
pub(crate) fn checkpoint(config: &Config) -> PathBuf {
    file(config, RUNNING)
}
// A checkpoint is only a report: it never selects anything for deletion. It is
// either the last progress of a run that died (a lower bound), or the final
// result of a run whose history write failed (finished_at is set). A run that
// already reached history is never recorded again. Only between cleanups: the
// checkpoint of one that is going on is its own.
pub(crate) fn recover(config: &Config) -> Result<()> {
    let path = checkpoint(config);
    if let Ok(Some(mut run)) = read::<Run>(&path) {
        if !history(config).iter().any(|h| h.id == run.id) {
            if run.finished_at == 0 {
                run.cancelled = true;
                run.finished_at = now();
                run.insist("Previous cleanup interrupted; recorded bytes are a lower bound".into());
            }
            record(config, &run)?;
        }
        remove_if_present(&path)?;
    }
    Ok(())
}
pub(crate) fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
// Caches whose removal stopped mid-tree; see Interrupted. An unreadable list is
// set aside: nothing is resumed, so nothing is deleted.
pub(crate) fn interrupted(config: &Config) -> std::result::Result<Vec<Interrupted>, Unreadable> {
    Ok(read(&file(config, RESUME))?.unwrap_or_default())
}
pub(crate) fn save_interrupted(config: &Config, pending: &[Interrupted]) -> Result<()> {
    let path = file(config, RESUME);
    if pending.is_empty() {
        remove_if_present(&path)
    } else {
        save(&path, &pending)
    }
}
// The saved policy, else the configured limits. Only the owner's saved policy
// can permit unattended deletion: when it is missing, cannot be read or fails
// validation (corrupt, or values from a newer version) every opt-in is off,
// whatever the configuration says. An unusable one is set aside. Unknown
// fields are tolerated; values are not.
pub fn policy(config: &Config) -> Policy {
    let path = file(config, POLICY);
    let saved = read::<Policy>(&path).and_then(|saved| {
        saved
            .map(|policy| valid(&policy).map(|()| policy))
            .transpose()
            .map_err(|error| quarantine(&path, &error))
    });
    let fallback = attended_only(&config.policy);
    if let Ok(saved) = saved {
        return saved.unwrap_or(fallback);
    }
    // Persist the off state in its place (once the original is kept aside), so
    // the next read cannot fall through to a configured opt-in the user may
    // have revoked.
    if fs::symlink_metadata(&path).is_err()
        && let Err(error) = save(&path, &fallback)
    {
        tracing::error!("fallback policy not saved: {error:#}");
    }
    fallback
}
pub fn save_policy(config: &Config, policy: &Policy) -> Result<()> {
    save(&file(config, POLICY), policy)
}
// Unreadable history is set aside and restarted, so a cleanup that already
// deleted is still recorded.
pub fn record(config: &Config, run: &Run) -> Result<()> {
    let mut history = history(config);
    // Unattended runs with nothing to clean keep one row per trigger among
    // the newest idle rows, with the latest time, rather than pushing real
    // cleanups out of the bounded history.
    let mut idle = history.iter().take_while(|h| h.idle());
    let previous = idle.position(|h| h.trigger == run.trigger);
    if run.idle()
        && let Some(previous) = previous
    {
        history.remove(previous);
    }
    history.insert(0, run.clone());
    history.truncate(RUNS);
    save(&file(config, HISTORY), &history)
}
