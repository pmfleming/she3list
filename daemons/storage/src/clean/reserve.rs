// Room that is kept for the disk on which there is none: nothing is moved before it is written
// down what it is, and a full disk is when a person asks for a cleanup.
//
// It is given up when a link finds no room, and made again when the cleanup has made some.
// These are several files, since a disk can also be out of files and not of bytes.
//
// Nothing else is deleted here. The folder is opened as the one of the removals is, and when
// it is not ours, or has anything in it that we have not put there, then all of it stays as it
// is and nothing is kept.
use super::vault::{beneath, directory, names, private};
use crate::state::{Owner, no_room};
use anyhow::{Context as _, Result, ensure};
use rustix::{
    fs::{AtFlags, CWD, Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with, unlinkat},
    io::Errno,
};
use std::{
    fs::File,
    io::{Read as _, Write as _},
    os::{fd::AsRawFd as _, unix::fs::MetadataExt as _},
    path::{Path, PathBuf},
};

// What one removal has to write at most: three links, where its deletion was stopped, and a
// folder on another mount with the link to it. Each needs a file, and a block when it is long.
const FILES: usize = 8;
const BYTES: usize = 8 * 1024;
// One that is being written. Only when it is on the disk does it get its number, so a file with
// a number is never half of one.
const MAKING: &str = "making";
// What is in each of them. A file system that compresses would keep less room for the same byte
// over and over.
const CONTENT: [u8; BYTES] = {
    let (mut content, mut at, mut state) = ([0; BYTES], 0, 0x9e37_79b9_7f4a_7c15_u64);
    while at < BYTES {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        content[at] = state.to_le_bytes()[3];
        at += 1;
    }
    content
};

pub(super) struct Reserve {
    path: PathBuf,
    user: u32,
    // Where the system shows our open files, each by its number.
    handles: &'static str,
}
impl Reserve {
    pub(super) fn of(holder: &Owner) -> Self {
        Self {
            path: holder.reserve(),
            user: crate::caches::uid(),
            handles: "/proc/self/fd",
        }
    }
    // The folder with nothing in it but ours, and the names that are there.
    fn open(&self, makes: bool) -> Result<(File, Vec<String>)> {
        let shown = self.path.display();
        let (state, name) = (self.path.parent(), self.path.file_name());
        let (state, name) = state.zip(name).context("Reserve name")?;
        let state = directory(state)?;
        // Without that, nothing that is made there could be told from what is not ours.
        ensure!(
            self.shows(&state),
            "{} does not show what the daemon has opened",
            self.handles
        );
        if makes && let Err(error) = mkdirat(&state, name, Mode::RWXU) {
            ensure!(error == Errno::EXIST, error);
        }
        let folder = beneath(&state, Path::new(name)).with_context(|| shown.to_string())?;
        ensure!(private(&folder, self.user)?, "{shown} is not private");
        let mut ours = vec![];
        for name in names(&folder)? {
            let name = name.to_string_lossy().into_owned();
            let known = self.is_ours(&folder, &name, || ());
            ensure!(
                known.is_ok_and(|it| it),
                "{shown}/{name} is not the daemon's"
            );
            ours.push(name);
        }
        Ok((folder, ours))
    }
    // Whether the system shows what we have opened. Opens nothing but the folder that it is.
    fn shows(&self, held: &File) -> bool {
        let flags = OFlags::PATH | OFlags::CLOEXEC;
        let same = || -> Result<bool> {
            let shown = openat(CWD, self.shown(held), flags, Mode::empty())?;
            let (shown, held) = (File::from(shown).metadata()?, held.metadata()?);
            Ok((shown.dev(), shown.ino()) == (held.dev(), held.ino()))
        };
        same().is_ok_and(|it| it)
    }
    fn shown(&self, held: &File) -> PathBuf {
        Path::new(self.handles).join(held.as_raw_fd().to_string())
    }
    // A plain file with one name and what we write into it: all of it, or for one that was not
    // finished the beginning. Nothing else is ever opened: to open a pipe lets through whoever
    // waits at it, and a device may do anything. So it is only held at first, which opens nothing,
    // and looked at. What is opened then is what is held, whatever has its name by now. Where the
    // system does not show what we hold, nothing counts as ours, and nothing is made.
    fn is_ours(&self, folder: &File, name: &str, seen_it: impl FnOnce()) -> Result<bool> {
        let whole = (0..FILES).any(|number| number.to_string() == name);
        if !whole && name != MAKING {
            return Ok(false);
        }
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let held = openat(folder, name, flags, Mode::empty())?;
        let held = File::from(held);
        let meta = held.metadata()?;
        let plain = meta.is_file() && meta.nlink() == 1 && meta.uid() == self.user;
        if !plain || meta.len() > BYTES as u64 || (whole && meta.len() != BYTES as u64) {
            return Ok(false);
        }
        seen_it();
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let file = File::from(openat(CWD, self.shown(&held), flags, Mode::empty())?);
        let mut content = vec![];
        file.take(BYTES as u64 + 1).read_to_end(&mut content)?;
        Ok(CONTENT.starts_with(&content) && (!whole || content.len() == BYTES))
    }
    // As far as there is room. What is there already stays.
    pub(super) fn make(&self) {
        let make = || -> Result<()> {
            let (folder, ours) = self.open(true)?;
            if ours.iter().any(|it| it == MAKING) {
                // From a daemon that has ended in the middle of it. An empty one of this user
                // is taken for that too, since a daemon can end before the first byte, and goes
                // whoever made it. And as with what is given up, no call deletes only the file
                // that was looked at: what its user puts in its place in that moment, by this
                // name and in this folder, goes.
                unlinkat(&folder, MAKING, AtFlags::empty())?;
            }
            for number in (0..FILES).map(|it| it.to_string()) {
                if !ours.contains(&number) {
                    keep(&folder, &number)?;
                }
            }
            Ok(())
        };
        if let Err(error) = make() {
            tracing::debug!("not all of the room is kept: {error:#}");
        }
    }
    // Why not all of it is there. A sentence for the state.
    pub(super) fn missing(&self) -> Option<String> {
        let none = |it: &anyhow::Error| it.downcast_ref() == Some(&Errno::NOENT);
        let why = match self.open(false) {
            Ok((_, ours)) if (0..FILES).all(|it| ours.contains(&it.to_string())) => return None,
            Err(error) if !none(&error) => format!("{error:#}"),
            // There was no room for it, or somebody has taken of it.
            _ => format!(
                "{} is not whole, and is made good after the next piece of work if there is room",
                self.path.display()
            ),
        };
        Some(format!(
            "Too little room is kept for cleaning a full disk: {why}"
        ))
    }
    // Whether there was anything to give up.
    fn give_up(&self) -> bool {
        let (folder, ours) = match self.open(false) {
            Ok(open) => open,
            Err(error) => {
                tracing::warn!("nothing can be given up for the full disk: {error:#}");
                return false;
            }
        };
        let gone = |it: &&String| unlinkat(&folder, it.as_str(), AtFlags::empty()).is_ok();
        let given = ours.iter().filter(gone).count();
        if given == 0 {
            return false;
        }
        // Some file systems have the room only then.
        let _ = folder.sync_all();
        tracing::info!("the disk is full: {given} files that were kept for that are given up");
        true
    }
    // Once more with the room that is kept, if there was none.
    pub(super) fn with_room<T>(&self, act: impl Fn() -> Result<T>) -> Result<T> {
        match act() {
            Err(error) if no_room(&error) && self.give_up() => act(),
            result => result,
        }
    }
}
fn keep(folder: &File, number: &str) -> Result<()> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    // When something has come there since the folder was looked through, that stays.
    let mut file = File::from(openat(folder, MAKING, flags, Mode::RUSR | Mode::WUSR)?);
    let mut write = || -> Result<()> {
        file.write_all(&CONTENT)?;
        file.sync_all()?;
        renameat_with(folder, MAKING, folder, number, RenameFlags::NOREPLACE)?;
        Ok(())
    };
    write().inspect_err(|_| _ = unlinkat(folder, MAKING, AtFlags::empty()))
}

#[cfg(test)]
mod tests;
