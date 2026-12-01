use crate::model::*;
use anyhow::{Result, ensure};
use shelllist_daemon_core::{AtomicFilePolicy, read_bytes_bounded, write_bytes_atomic};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub fn directory(config: &Config) -> PathBuf {
    config.home.join(".local/state/storage-daemon")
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
#[cfg(test)]
thread_local! {
    // State file names whose writes fail with ENOSPC on this test thread.
    pub(crate) static FULL: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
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
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    ensure!(
        fs::canonicalize(parent)? == parent,
        "Symlinked state directory"
    );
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
    fs::create_dir_all(&path)?;
    ensure!(
        fs::canonicalize(&path)? == path,
        "Symlinked state directory"
    );
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path.join("operation.lock"))?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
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
// Call only while holding the operation lock: an existing running checkpoint
// may belong to the independent shutdown worker until that lock is available.
// A checkpoint is only a report: it never selects anything for deletion. It is
// either the last progress of a run that died (a lower bound), or the final
// result of a run whose history write failed (finished_at is set). A run that
// already reached history is never recorded again.
pub(crate) fn recover(config: &Config) -> Result<()> {
    let path = directory(config).join("running.json");
    if let Some(mut run) = load::<Run>(&path)? {
        let history: Vec<Run> = load(&directory(config).join("history.json"))?.unwrap_or_default();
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
// Caches whose removal stopped mid-tree; see Interrupted. Lock required.
pub(crate) fn interrupted(config: &Config) -> Result<Vec<Interrupted>> {
    Ok(load(&directory(config).join("resume.json"))?.unwrap_or_default())
}
pub(crate) fn save_interrupted(config: &Config, pending: &[Interrupted]) -> Result<()> {
    let path = directory(config).join("resume.json");
    if pending.is_empty() {
        remove_if_present(&path)
    } else {
        save(&path, &pending)
    }
}
pub fn policy(config: &Config) -> Result<Policy> {
    let value: Policy =
        load(&directory(config).join("policy.json"))?.unwrap_or_else(|| config.policy.clone());
    value.validate()?;
    Ok(value)
}
pub fn record(config: &Config, run: &Run) -> Result<()> {
    let path = directory(config).join("history.json");
    let mut history: Vec<Run> = load(&path)?.unwrap_or_default();
    // Daily shutdowns with nothing to clean keep one row, with the latest time,
    // rather than pushing real cleanups out of the bounded history.
    if run.idle_shutdown() && history.first().is_some_and(Run::idle_shutdown) {
        history.remove(0);
    }
    history.insert(0, run.clone());
    history.truncate(50);
    save(&path, &history)
}
