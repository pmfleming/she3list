//! Putting a new database file in the place of the old one, whole or not at all.
//!
//! The new file is made as `history.db-new`. Renaming it to `history.db-ready`, or in a wipe
//! to `history.db-wiped`, is the one step that decides: before it, the old file is the history; after it, the new one is,
//! and [`finish`] may be repeated until nothing is left of the old file. The old log must
//! go before the new file takes the name, or the engine would apply it to the new one.
use super::files::{SIDECARS, directory, exists_unfollowed, remove, sidecar, sync_directory};
use crate::backend::{BackendError, BackendResult, operation_error};
use shelllist_daemon_core::{AtomicFilePolicy, write_bytes_atomic};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// The names of a new file that is decided: one with the same history, and an empty one.
pub(super) const READY: &str = "-ready";
pub(super) const WIPED: &str = "-wiped";

/// What is still to be done of a wipe when the history is empty. It is a word in a file beside
/// the history, which is there from the moment that the wipe is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfinished {
    /// Everything: to clear the clipboard, and to remove what was made from the history.
    Clear,
    /// Only not to record what is on the clipboard, which could not be cleared. Whoever wiped
    /// the history knows that, and may have copied something else since.
    Skip,
}
const WIPING: &str = "-wiping";
const CLEAR: &[u8] = b"clear\n";

pub(super) fn unfinished(path: &Path) -> BackendResult<Option<Unfinished>> {
    match fs::read(sidecar(path, WIPING)) {
        Ok(word) if word == CLEAR => Ok(Some(Unfinished::Clear)),
        // Also if the word is not known: this one takes nothing from anybody.
        Ok(_) => Ok(Some(Unfinished::Skip)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(operation_error(error)),
    }
}

pub(super) fn set_unfinished(path: &Path, left: Option<Unfinished>) -> BackendResult<()> {
    let word = match left {
        Some(Unfinished::Clear) => CLEAR,
        Some(Unfinished::Skip) => b"skip\n",
        None => {
            remove(&sidecar(path, WIPING))?;
            return sync_directory(directory(path)?);
        }
    };
    let file = sidecar(path, WIPING);
    write_bytes_atomic(&file, word, AtomicFilePolicy::PRIVATE).map_err(operation_error)?;
    sync_directory(directory(path)?)
}

/// Where the new file is made. What an interrupted attempt left there is removed.
pub(super) fn begin(path: &Path) -> BackendResult<PathBuf> {
    let new = sidecar(path, "-new");
    for suffix in SIDECARS {
        remove(&sidecar(&new, suffix))?;
    }
    remove(&new)?;
    Ok(new)
}

/// From here on the new file is the history. It must be closed and without a log. After an
/// error nothing is decided, unless that is uncertain.
pub(super) fn decide(path: &Path, name: &str) -> BackendResult<()> {
    let (new, ready) = (sidecar(path, "-new"), sidecar(path, name));
    fs::File::open(&new)
        .and_then(|file| file.sync_all())
        .map_err(operation_error)?;
    for suffix in SIDECARS {
        remove(&sidecar(&new, suffix))?;
    }
    fs::rename(&new, &ready).map_err(operation_error)?;
    sync_directory(directory(path)?).map_err(|error| match fs::rename(&ready, &new) {
        Ok(()) => error,
        Err(_) => BackendError::uncertain(error.to_string()),
    })
}

/// Whether a wipe was decided but not finished.
pub(super) fn is_wipe(path: &Path) -> BackendResult<bool> {
    exists_unfollowed(&sidecar(path, WIPED))
}

/// Remove the old file and its log, if a replacement was decided.
pub(super) fn finish(path: &Path) -> BackendResult<()> {
    let name = if is_wipe(path)? { WIPED } else { READY };
    let ready = sidecar(path, name);
    if !exists_unfollowed(&ready)? {
        return Ok(());
    }
    for suffix in SIDECARS {
        remove(&sidecar(path, suffix))?;
    }
    sync_directory(directory(path)?)?;
    if name == WIPED {
        set_unfinished(path, Some(Unfinished::Clear))?;
    }
    fs::rename(&ready, path).map_err(operation_error)?;
    sync_directory(directory(path)?)
}
