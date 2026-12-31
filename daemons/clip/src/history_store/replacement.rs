//! Putting a new database file in the place of the old one, whole or not at all.
//!
//! The new file is made as `history.db-new`. Renaming it to `history.db-ready` is the one
//! step that decides: before it, the old file is the history; after it, the new one is,
//! and [`finish`] may be repeated until nothing is left of the old file. The old log must
//! go before the new file takes the name, or the engine would apply it to the new one.
use super::files::{SIDECARS, directory, exists_unfollowed, remove, sidecar, sync_directory};
use crate::backend::{BackendResult, operation_error};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Where the new file is made. What an interrupted attempt left there is removed.
pub(super) fn begin(path: &Path) -> BackendResult<PathBuf> {
    let new = sidecar(path, "-new");
    for suffix in SIDECARS {
        remove(&sidecar(&new, suffix))?;
    }
    remove(&new)?;
    Ok(new)
}

/// From here on the new file is the history. It must be closed and without a log.
pub(super) fn decide(path: &Path) -> BackendResult<()> {
    let new = sidecar(path, "-new");
    fs::File::open(&new)
        .and_then(|file| file.sync_all())
        .map_err(operation_error)?;
    for suffix in SIDECARS {
        remove(&sidecar(&new, suffix))?;
    }
    fs::rename(&new, sidecar(path, "-ready")).map_err(operation_error)?;
    sync_directory(directory(path)?)
}

/// Remove the old file and its log, if a replacement was decided.
pub(super) fn finish(path: &Path) -> BackendResult<()> {
    let ready = sidecar(path, "-ready");
    if !exists_unfollowed(&ready)? {
        return Ok(());
    }
    for suffix in SIDECARS {
        remove(&sidecar(path, suffix))?;
    }
    sync_directory(directory(path)?)?;
    fs::rename(&ready, path).map_err(operation_error)?;
    sync_directory(directory(path)?)
}
