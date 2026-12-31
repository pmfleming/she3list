//! Large contents, each in a file of its own beside the database.
//!
//! A file is complete and on the disk before a row names it, and its row is gone before
//! it is removed. So whatever a crash leaves behind is a file without a row, which
//! [`Contents::sweep`] removes at the next start. The names are random: they say nothing
//! about what is inside, and not that two files are the same.
use super::files::{private_directory, private_file, remove, sync_directory};
use crate::backend::{BackendError, BackendResult, invalid_data, operation_error};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

/// Contents up to this size stay in the database, which is nearly every copy.
pub(super) const INLINE_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(super) struct Contents {
    directory: PathBuf,
    /// Files that are written but not yet named by a row.
    pending: Arc<Mutex<HashSet<String>>>,
}

/// A file that no row names yet. It is removed again unless it is kept.
pub(super) struct Pending {
    contents: Contents,
    name: String,
    kept: bool,
}

impl Contents {
    pub fn open(directory: PathBuf) -> BackendResult<Self> {
        private_directory(&directory)?;
        Ok(Self {
            directory,
            pending: Arc::default(),
        })
    }

    /// Write `bytes` to a new file, down to the disk.
    pub fn write(&self, bytes: &[u8]) -> BackendResult<Pending> {
        let name = uuid::Uuid::new_v4().simple().to_string();
        self.pending().insert(name.clone());
        let pending = Pending {
            contents: self.clone(),
            name,
            kept: false,
        };
        let mut file = private_file(&self.directory.join(&pending.name), true)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(operation_error)?;
        sync_directory(&self.directory)?;
        Ok(pending)
    }

    /// Open the file a row names. Its size is all that is checked: that a file was cut
    /// short or exchanged must not go unnoticed, and reading it twice is not worth more.
    pub fn read(&self, name: &str, size: u64) -> BackendResult<File> {
        let file = private_file(&self.path(name)?, false)
            .map_err(|_| BackendError::unavailable("Clipboard content file is missing"))?;
        if file.metadata().map_err(operation_error)?.len() != size {
            return Err(invalid_data("Clipboard content file has the wrong size"));
        }
        Ok(file)
    }

    /// Remove files whose rows are gone.
    pub fn remove(&self, names: &[String]) -> BackendResult<()> {
        if names.is_empty() {
            return Ok(());
        }
        // The first failure is reported, and the others are removed all the same.
        let removed = names
            .iter()
            .map(|name| remove(&self.path(name)?))
            .fold(Ok(()), BackendResult::and);
        removed.and(sync_directory(&self.directory))
    }

    /// Remove every file that is not in `named`, except those just being written.
    pub fn sweep(&self, named: &HashSet<String>) -> BackendResult<usize> {
        let (mut removed, mut result) = (0, Ok(()));
        for entry in fs::read_dir(&self.directory).map_err(operation_error)? {
            let name = entry.map_err(operation_error)?.file_name();
            // Asked for each file, or one that is written meanwhile would be lost.
            let wanted = name
                .to_str()
                .is_some_and(|name| named.contains(name) || self.pending().contains(name));
            if !wanted {
                result = result.and(remove(&self.directory.join(name)));
                removed += 1;
            }
        }
        if removed > 0 {
            sync_directory(&self.directory)?;
        }
        result.map(|()| removed)
    }

    /// Only names as [`Self::write`] makes them, so that no row leads out of the folder.
    fn path(&self, name: &str) -> BackendResult<PathBuf> {
        if name.len() != 32 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid_data("Invalid clipboard content file name"));
        }
        Ok(self.directory.join(name))
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Pending {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The bytes just written, to compare them.
    pub fn read(&self, size: u64) -> BackendResult<File> {
        self.contents.read(&self.name, size)
    }

    /// A row names the file now, or may do so.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.kept
            && let Err(error) = remove(&self.contents.directory.join(&self.name))
        {
            tracing::warn!(%error, "An unused clipboard content file is left until the next start");
        }
        self.contents.pending().remove(&self.name);
    }
}

/// Whether two contents of the same size are the same, without holding either.
pub(super) fn same(mut left: impl Read, mut right: impl Read) -> BackendResult<bool> {
    let mut buffers = [vec![0; 64 * 1024], vec![0; 64 * 1024]];
    loop {
        let [one, two] = &mut buffers;
        let count = left.read(one).map_err(operation_error)?;
        if count == 0 {
            return Ok(right.read(&mut two[..1]).map_err(operation_error)? == 0);
        }
        match right.read_exact(&mut two[..count]) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(operation_error(error)),
        }
        if one[..count] != two[..count] {
            return Ok(false);
        }
    }
}
