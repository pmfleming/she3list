//! Private files of the store: opened, created and renamed so that no other user can
//! read them and nothing is followed to a place outside.
use super::current_uid;
use crate::backend::{BackendError, BackendResult, invalid_data, operation_error};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// What this engine and SQLite may keep beside the database file. Of these, the daemon's own
/// engine writes only the first. A wipe removes them all, and a reset takes them all along.
pub(super) const SIDECARS: [&str; 4] = ["-wal", "-shm", "-tshm", "-journal"];

pub(super) fn private_file(path: &Path, create_new: bool) -> BackendResult<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(create_new)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .map_err(operation_error)?;
    let meta = file.metadata().map_err(operation_error)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != current_uid() {
        return Err(invalid_data("Unsafe history file ownership or type"));
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(operation_error)?;
    Ok(file)
}

/// Whether `path` exists, without following a symlink at it.
pub(super) fn exists_unfollowed(path: &Path) -> BackendResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(operation_error(error)),
    }
}

/// Open or create a private file; the flag reports whether it was created.
pub(super) fn open_private(path: &Path) -> BackendResult<(File, bool)> {
    let created = !exists_unfollowed(path)?;
    Ok((private_file(path, created)?, created))
}

pub(super) fn protect_sidecars(path: &Path) -> BackendResult<()> {
    for suffix in SIDECARS {
        let side = sidecar(path, suffix);
        if exists_unfollowed(&side)? {
            private_file(&side, false)?;
        }
    }
    Ok(())
}

/// A directory of our own that nobody else may enter, created if it is missing.
pub(super) fn private_directory(path: &Path) -> BackendResult<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(operation_error)?;
    let meta = fs::symlink_metadata(path).map_err(operation_error)?;
    if !meta.is_dir() || meta.uid() != current_uid() {
        return Err(invalid_data("Unsafe history directory ownership"));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(operation_error)
}

/// Create the store's directory privately. Symlinked ancestry is rejected
/// rather than trusting a writable redirected store.
pub(super) fn secure_directory(path: &Path) -> BackendResult<()> {
    let root = directory(path)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .map_err(operation_error)?;
    for ancestor in root.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if fs::symlink_metadata(ancestor)
            .map_err(operation_error)?
            .file_type()
            .is_symlink()
        {
            return Err(invalid_data("Symlink history directories are not allowed"));
        }
    }
    private_directory(root)
}

/// The directory a file of the store is in.
pub(super) fn directory(path: &Path) -> BackendResult<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| invalid_data("History database needs a parent directory"))
}

/// Makes created, renamed and removed names survive a loss of power.
pub(super) fn sync_directory(path: &Path) -> BackendResult<()> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(operation_error)
}

/// Removes a file that may already be gone.
pub(super) fn remove(path: &Path) -> BackendResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(operation_error(error)),
    }
}

pub(super) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// The store's exclusive owner lock, released on drop.
pub(super) struct Owner(File);
impl Owner {
    /// Fails while another process (normally the daemon) owns the store.
    pub fn acquire(path: &Path) -> BackendResult<Self> {
        let (lock, _) = open_private(&sidecar(path, ".lock"))?;
        lock.try_lock()
            .map_err(|_| BackendError::unavailable("History database already has an owner"))?;
        Ok(Self(lock))
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
