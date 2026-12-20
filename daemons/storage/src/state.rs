use crate::{
    model::{Config, Interrupted, Policy, Run, Snapshot, now, now_ms},
    units::Membership,
};
use anyhow::{Context, Result, ensure};
use rustix::fs::{FlockOperation, Mode, OFlags};
use shelllist_daemon_core::{AtomicFilePolicy, read_bytes_bounded, write_bytes_atomic};
use std::{
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub const SNAPSHOT: &str = "snapshot.json";
pub const HISTORY: &str = "history.json";
const POLICY: &str = "policy.json";
const RUNNING: &str = "running.json";
const RESUME: &str = "resume.json";
// Which units each band of the saved snapshot holds; never in `getState`.
const UNITS: &str = "units.json";

pub fn directory(config: &Config) -> PathBuf {
    match &config.state_directory {
        Some(path) => path.clone(),
        None => config.home.join(".local/state/storage-daemon"),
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
pub fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    read_bytes_bounded(path, 16 * 1024 * 1024)?
        .map(|bytes| Ok(serde_json::from_slice(&bytes)?))
        .transpose()
}
// Whether the reader holds the operation lock. Every state writer holds it,
// so only then is an unreadable file the one on disk, safe to rename aside
// rather than a file another writer has just replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    Locked,
    Shared,
}
// A state file that could not be used. With the lock it has been renamed to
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
// bad file (corrupt, foreign, from a newer version) must not stop the daemon,
// the timer or shutdown for good: it is set aside, logged, and treated as absent.
pub fn read<T: serde::de::DeserializeOwned>(
    path: &Path,
    access: Access,
) -> std::result::Result<Option<T>, Unreadable> {
    load(path).map_err(|error| quarantine(path, &error, access))
}
// The persisted value, or None when it is absent or unreadable.
fn read_or_none<T: serde::de::DeserializeOwned>(path: &Path, access: Access) -> Option<T> {
    read(path, access).ok().flatten()
}
pub fn snapshot(config: &Config, access: Access) -> Option<Snapshot> {
    read_or_none(&file(config, SNAPSHOT), access)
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
            eprintln!("storage-daemon: unit membership not saved: {error:#}");
            let _ = remove_if_present(&path);
        }
    }
    save(&file(config, SNAPSHOT), snapshot)
}
// The saved unit membership, when it belongs to the scan `revision` names.
// Lock required; an unreadable one is set aside, and its bands wait for the
// next scan.
pub(crate) fn membership(config: &Config, revision: &str) -> Option<Membership> {
    read_or_none::<Membership>(&file(config, UNITS), Access::Locked)
        .filter(|membership| membership.revision == revision)
}
pub fn history(config: &Config, access: Access) -> Vec<Run> {
    read_or_none(&file(config, HISTORY), access).unwrap_or_default()
}
fn quarantine(path: &Path, error: &anyhow::Error, access: Access) -> Unreadable {
    let shown = path.display();
    let message = if access == Access::Locked {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".unreadable-{}", now_ms()));
        let aside = path.with_file_name(name);
        match fs::rename(path, &aside) {
            Ok(()) => format!(
                "{shown} unreadable ({error:#}); kept as {}, using defaults",
                aside.display()
            ),
            Err(rename) => format!("{shown} unreadable ({error:#}); not set aside: {rename}"),
        }
    } else {
        format!("{shown} unreadable ({error:#}); using defaults")
    };
    eprintln!("storage-daemon: {message}");
    Unreadable(message)
}
#[cfg(test)]
thread_local! {
    // State file names whose writes fail with ENOSPC on this test thread.
    pub(crate) static FULL: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
fn private_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    ensure!(fs::canonicalize(path)? == path, "Symlinked state directory");
    Ok(())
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
    let parent = path.parent().context("State file without a directory")?;
    private_directory(parent)?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    let data = serde_json::to_vec(value)?;
    ensure!(
        data.len() <= 16 * 1024 * 1024,
        "Storage state exceeds limit"
    );
    write_bytes_atomic(path, &data, AtomicFilePolicy::PRIVATE)?;
    Ok(())
}
pub fn lock(config: &Config) -> Result<File> {
    let path = directory(config);
    private_directory(&path)?;
    let file = File::from(rustix::fs::open(
        path.join("operation.lock"),
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive)?;
    Ok(file)
}
pub fn try_lock(config: &Config) -> Result<Option<File>> {
    match lock(config) {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error.downcast_ref::<rustix::io::Errno>()
                == Some(&rustix::io::Errno::WOULDBLOCK) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
// What the holder of the operation lock is doing, for a session daemon that
// finds the lock taken: `storage.getState` then says "external inventory" or
// "external cleanup" instead of guessing. Only a report, never a decision:
// it is written after the lock is taken and removed before it is released, so
// a missing, stale or unreadable file only means the guess comes back.
const ACTIVITY: &str = "activity.json";
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Inventory,
    Cleanup,
}
// Removes the announced activity when dropped; bind it after the lock guard
// so that it goes first.
pub struct Announcement<'a>(&'a Config);
impl Drop for Announcement<'_> {
    fn drop(&mut self) {
        let _ = remove_if_present(&file(self.0, ACTIVITY));
    }
}
// Call only while holding the operation lock.
pub fn announce(config: &Config, activity: Activity) -> Announcement<'_> {
    declare(config, activity);
    Announcement(config)
}
// A change of phase under an announcement. Best effort: a full disk leaves
// the previous activity, or none.
pub fn declare(config: &Config, activity: Activity) {
    if let Err(error) = save(&file(config, ACTIVITY), &activity) {
        eprintln!("storage-daemon: {ACTIVITY} not saved: {error:#}");
    }
}
// What another process holding the lock announced, read without the lock and
// never set aside.
pub fn activity(config: &Config) -> Option<Activity> {
    load(&file(config, ACTIVITY)).ok().flatten()
}
pub(crate) fn checkpoint(config: &Config) -> PathBuf {
    file(config, RUNNING)
}
// Call only while holding the operation lock: an existing running checkpoint
// may belong to the independent shutdown worker until that lock is available.
// A checkpoint is only a report: it never selects anything for deletion. It is
// either the last progress of a run that died (a lower bound), or the final
// result of a run whose history write failed (finished_at is set). A run that
// already reached history is never recorded again.
pub(crate) fn recover(config: &Config) -> Result<()> {
    let path = checkpoint(config);
    if let Ok(Some(mut run)) = read::<Run>(&path, Access::Locked) {
        let history = history(config, Access::Locked);
        if run.id.is_empty() || !history.iter().any(|h| h.id == run.id) {
            if run.finished_at == 0 {
                run.cancelled = true;
                run.finished_at = now();
                run.details
                    .push("Previous cleanup interrupted; recorded bytes are a lower bound".into());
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
// Caches whose removal stopped mid-tree; see Interrupted. Lock required. An
// unreadable list is set aside: nothing is resumed, so nothing is deleted.
pub(crate) fn interrupted(config: &Config) -> std::result::Result<Vec<Interrupted>, Unreadable> {
    Ok(read(&file(config, RESUME), Access::Locked)?.unwrap_or_default())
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
pub fn policy(config: &Config, access: Access) -> Policy {
    let path = file(config, POLICY);
    let saved = read::<Policy>(&path, access).and_then(|saved| {
        saved
            .map(|policy| policy.validate().map(|()| policy))
            .transpose()
            .map_err(|error| quarantine(&path, &error, access))
    });
    let fallback = config.policy.attended_only();
    if let Ok(saved) = saved {
        return saved.unwrap_or(fallback);
    }
    // Persist the off state in its place (once the original is kept aside), so
    // the next read cannot fall through to a configured opt-in the user may
    // have revoked.
    if access == Access::Locked
        && fs::symlink_metadata(&path).is_err()
        && let Err(error) = save(&path, &fallback)
    {
        eprintln!("storage-daemon: fallback policy not saved: {error:#}");
    }
    fallback
}
pub fn save_policy(config: &Config, policy: &Policy) -> Result<()> {
    save(&file(config, POLICY), policy)
}
// Call only while holding the operation lock. Unreadable history is set aside
// and restarted, so a cleanup that already deleted is still recorded.
pub fn record(config: &Config, run: &Run) -> Result<()> {
    let mut history = history(config, Access::Locked);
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
    history.truncate(50);
    save(&file(config, HISTORY), &history)
}
