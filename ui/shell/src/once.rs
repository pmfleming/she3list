//! One shell per compositor.
//!
//! Hyprland sends a global shortcut to every program that offers it, without an
//! error. Two shells would both open their panel. So the shell holds a lock on a
//! file for as long as it lives. The system lets go of it when the process ends,
//! however it ends, so a crash leaves nothing to clean up.

use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

/// Where the files of one shell are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    folder: PathBuf,
    display: String,
}

impl Place {
    /// The user's runtime folder, and a name for each compositor in it, so that a
    /// nested one can have a shell of its own.
    pub fn from_environment() -> Result<Self> {
        let folder = std::env::var_os("XDG_RUNTIME_DIR").context("no XDG_RUNTIME_DIR")?;
        let display = std::env::var_os("WAYLAND_DISPLAY").context("no WAYLAND_DISPLAY")?;
        Self::new(folder.into(), Path::new(&display))
    }

    /// `display` is a name or a whole path.
    fn new(folder: PathBuf, display: &Path) -> Result<Self> {
        let Some(display) = display.file_name() else {
            bail!("WAYLAND_DISPLAY has no name in it");
        };
        let display = display.to_string_lossy().into_owned();
        Ok(Self { folder, display })
    }

    fn file(&self, ending: &str) -> PathBuf {
        let name = format!("she3list-{}.{ending}", self.display);
        self.folder.join(name)
    }

    /// The file that is locked.
    pub fn lock(&self) -> PathBuf {
        self.file("lock")
    }

    /// The socket for [`crate::link`].
    pub fn socket(&self) -> PathBuf {
        self.file("sock")
    }
}

/// Proof that this is the only shell. Dropping it lets another one start.
#[must_use = "dropping this lets another shell start"]
#[derive(Debug)]
pub struct Lock(#[expect(dead_code, reason = "held for its lock")] File);

/// Takes the lock at `path`, or `None` if another shell has it.
pub fn claim(path: &Path) -> Result<Option<Lock>> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        // Sticky, or a cleaner of the runtime folder may remove it, and the next
        // shell would lock another file of the same name.
        .mode(0o1600)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_has_it_at_a_time() {
        let name = format!("she3list-test-{}.lock", std::process::id());
        let path = std::env::temp_dir().join(name);
        let first = claim(&path).unwrap();
        assert!(first.is_some());
        assert!(claim(&path).unwrap().is_none());
        assert!(claim(&path).unwrap().is_none(), "asking takes nothing");
        drop(first);
        assert!(
            claim(&path).unwrap().is_some(),
            "an old file is no hindrance"
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn every_compositor_has_its_own() {
        let place = |display: &str| Place::new("/run/user/7".into(), display.as_ref());
        let one = place("wayland-1").unwrap();
        assert_eq!(one.lock(), Path::new("/run/user/7/she3list-wayland-1.lock"));
        assert_eq!(
            one.socket(),
            Path::new("/run/user/7/she3list-wayland-1.sock")
        );
        assert_ne!(one, place("wayland-2").unwrap());
        assert_eq!(one, place("/run/user/7/wayland-1").unwrap());
        assert!(place("").is_err());
    }
}
