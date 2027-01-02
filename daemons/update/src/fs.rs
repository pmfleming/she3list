//! Durable state primitives. Callers hold a family/deployment lock throughout.
use anyhow::{Context, Result, ensure};
use nix::fcntl::{Flock, FlockArg};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};
use tempfile::NamedTempFile;

pub fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

pub fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().context("state file has no parent")?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    sync_dir(parent)
}

pub fn atomic_link(path: &Path, target: &Path) -> Result<()> {
    let parent = path.parent().context("link has no parent")?;
    let temporary = NamedTempFile::new_in(parent)?.into_temp_path();
    fs::remove_file(&temporary)?;
    std::os::unix::fs::symlink(target, &temporary)?;
    fs::rename(&temporary, path)?;
    sync_dir(parent)
}

pub fn remove(path: &Path) -> Result<()> {
    if optional_io(fs::remove_file(path))?.is_some() {
        sync_dir(path.parent().context("missing parent")?)?;
    }
    Ok(())
}

fn optional_io<T>(result: std::io::Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn optional(path: &Path) -> Result<Option<Vec<u8>>> {
    optional_io(fs::read(path))
}
/// Inspect a directory entry without following its final symlink. Only ENOENT
/// is absence; permission and traversal failures must never look like clean state.
pub fn optional_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    optional_io(fs::symlink_metadata(path))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    optional(path)?
        .map(|bytes| Ok(serde_json::from_slice(&bytes)?))
        .transpose()
}

pub fn write_json(path: &Path, value: &impl Serialize, mode: u32) -> Result<()> {
    atomic_write(path, &serde_json::to_vec(value)?, mode)
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn open_regular(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "source must be a regular file: {}",
        path.display()
    );
    Ok(file)
}

pub fn read_regular(path: &Path) -> Result<Vec<u8>> {
    read_bounded(path, 64 * 1024 * 1024, "source file exceeds size limit")
}

/// Bounded regular-file reads preserve the no-symlink/no-device policy.
pub(crate) fn read_bounded(path: &Path, limit: u64, message: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "{message}");
    Ok(bytes)
}

/// `read_bounded`, where only a missing final entry is absence.
pub(crate) fn optional_bounded(path: &Path, limit: u64, message: &str) -> Result<Option<Vec<u8>>> {
    optional_metadata(path)?
        .map(|_| read_bounded(path, limit, message))
        .transpose()
}

/// `optional_bounded` JSON.
pub(crate) fn optional_bounded_json<T: DeserializeOwned>(
    path: &Path,
    limit: u64,
    message: &str,
) -> Result<Option<T>> {
    optional_bounded(path, limit, message)?
        .map(|bytes| Ok(serde_json::from_slice(&bytes)?))
        .transpose()
}

pub fn file_hash(path: &Path) -> Result<String> {
    Ok(hash(&read_regular(path)?))
}

pub fn restore(path: &Path, data: &Option<Vec<u8>>) -> Result<()> {
    match data {
        Some(bytes) => atomic_write(path, bytes, 0o644),
        None => remove(path),
    }
}

pub fn private_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_dir() && m.uid() == nix::unistd::geteuid().as_raw() && m.mode() & 0o022 == 0,
        "untrusted state directory: {}",
        path.display()
    );
    Ok(())
}

pub fn lock(path: &Path, create: bool) -> Result<Option<Flock<File>>> {
    let file = OpenOptions::new()
        .read(true)
        .write(create)
        .create(create)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC)
        .open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.is_file() && m.uid() == nix::unistd::geteuid().as_raw() && m.mode() & 0o022 == 0,
        "untrusted lock: {}",
        path.display()
    );
    match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
        Ok(lock) => Ok(Some(lock)),
        Err((_, nix::errno::Errno::EWOULDBLOCK)) => Ok(None),
        Err((_, e)) => Err(e.into()),
    }
}

/// Whether somebody holds it now. For who only reads: the lock is of root, and stays so.
pub fn is_held(path: &Path) -> Result<bool> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_CLOEXEC)
        .open(path)?;
    match Flock::lock(file, FlockArg::LockSharedNonblock) {
        Ok(_) => Ok(false),
        Err((_, nix::errno::Errno::EWOULDBLOCK)) => Ok(true),
        Err((_, e)) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::read_bounded;

    #[test]
    fn bounded_reads_accept_the_limit_but_reject_oversize_and_non_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(read_bounded(&path, 3, "too large").unwrap(), b"abc");
        assert_eq!(
            read_bounded(&path, 2, "too large").unwrap_err().to_string(),
            "too large"
        );
        assert!(read_bounded(dir.path(), 3, "too large").is_err());
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_bounded(&link, 3, "too large").is_err());
        let fifo = dir.path().join("fifo");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
        assert!(read_bounded(&fifo, 3, "too large").is_err());
    }
}
