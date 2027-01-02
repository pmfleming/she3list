// Room that is kept for the disk on which there is none: nothing is moved before it is written
// down what it is, and a full disk is when a person asks for a cleanup.
//
// It is given up when a link finds no room, and made again when the cleanup has made some.
// These are several files, since a disk can also be out of files and not of bytes.
use crate::state::Owner;
use rustix::io::Errno;
use std::{
    fs::{self, File},
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

// What one removal has to write at most: three links, where its deletion was stopped, and a
// folder on another mount with the link to it. Each needs a file, and a block when it is long.
const FILES: usize = 8;
const BYTES: usize = 8 * 1024;

pub(super) struct Reserve {
    folder: PathBuf,
}
impl Reserve {
    pub(super) fn of(holder: &Owner) -> Self {
        Self {
            folder: holder.reserve(),
        }
    }
    fn files(&self) -> impl Iterator<Item = PathBuf> + use<'_> {
        (0..FILES).map(|number| self.folder.join(number.to_string()))
    }
    // As far as there is room. What is there already stays.
    pub(super) fn make(&self) {
        let _ = fs::DirBuilder::new().mode(0o700).create(&self.folder);
        for path in self.files() {
            let whole = |it: fs::Metadata| it.is_file() && it.len() == BYTES as u64;
            if fs::symlink_metadata(&path).is_ok_and(whole) {
                continue;
            }
            if let Err(error) = keep(&path) {
                let _ = fs::remove_file(&path);
                tracing::info!("no room is kept for the next removal: {error}");
                return;
            }
        }
    }
    // Whether there was anything to give up.
    fn give_up(&self) -> bool {
        let given = self.files().filter(|it| fs::remove_file(it).is_ok());
        if given.count() == 0 {
            return false;
        }
        // Some file systems have the room only then.
        let _ = File::open(&self.folder).and_then(|it| it.sync_all());
        true
    }
    // Once more with the room that is kept, if there was none.
    pub(super) fn with_room<T>(&self, act: impl Fn() -> anyhow::Result<T>) -> anyhow::Result<T> {
        match act() {
            Err(error) if no_room(&error) && self.give_up() => act(),
            result => result,
        }
    }
}
fn keep(path: &Path) -> std::io::Result<()> {
    let _ = fs::remove_file(path);
    let mut new = File::options();
    let mut file = new.write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(&[b'.'; BYTES])
}
pub(super) fn no_room(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref(), Some(&(Errno::NOSPC | Errno::DQUOT)))
}
