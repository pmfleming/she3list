//! Durable state primitives. Callers hold a family/deployment lock throughout.
use anyhow::{Context, Result, ensure};
use nix::fcntl::{Flock, FlockArg};
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::Write,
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

pub fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => sync_dir(path.parent().context("missing parent")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_replacement_does_not_follow_symlink() {
        let t = tempfile::tempdir().unwrap();
        let victim = t.path().join("victim");
        let state = t.path().join("state");
        fs::write(&victim, b"keep").unwrap();
        std::os::unix::fs::symlink(&victim, &state).unwrap();
        atomic_write(&state, b"new", 0o644).unwrap();
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
        assert_eq!(fs::read(&state).unwrap(), b"new");
        assert_eq!(fs::metadata(state).unwrap().mode() & 0o777, 0o644);
    }
    #[test]
    fn contention_and_symlink_lock() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("lock");
        let held = lock(&p, true).unwrap().unwrap();
        assert!(lock(&p, true).unwrap().is_none());
        drop(held);
        fs::remove_file(&p).unwrap();
        std::os::unix::fs::symlink(t.path().join("target"), &p).unwrap();
        assert!(lock(&p, true).is_err());
    }
}
