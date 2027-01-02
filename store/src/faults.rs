//! Failures on demand. Without the `testing` feature nothing can be armed and
//! every check below compiles to nothing.
use crate::error::EngineError;
use std::{io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The database cannot be opened.
    Open,
    /// The engine panics while the first process checks the file.
    CheckPanics,
    /// The check finds damage that is not there.
    CheckErrs,
    /// The engine panics while the file is opened for use.
    OpenPanics,
    /// Another file, which the test has put beside the database with the ending
    /// `.other`, takes its place after the check and before it is opened.
    ReplaceBeforeOpening,
    /// The log of the database, which the test has moved to the same place, comes back then.
    LogBeforeOpening,
    /// Another log or another database, whichever the test has put there with the ending
    /// `.other`, takes its place when the store has judged the log and is about to look at it
    /// for the last time before it takes it away.
    LogBeforeParting,
    /// The same when it has looked for the last time.
    LogAtParting,
    /// Another log is there as soon as the one that did not belong to the database was set
    /// aside. The test has put it beside that place, with the ending `.other`.
    LogAfterParting,
    /// The same while that one is being set aside: it has its new name already.
    LogWhileParting,
    /// The process dies when that one has its new name, before the store has looked at it there.
    PartingPanics,
    /// The log of a database that is gone is deleted, and then the disk fails.
    DeletedLogNotSynced,
    /// The clock of the computer was a day behind until now, and is corrected.
    ClockCorrected,
    /// The other database takes its place as soon as that is open.
    ReplaceAfterOpening,
    /// The same after the check, before the replacement of a damaged database
    /// begins.
    ReplaceBeforeReplacing,
    /// The same when that has written down what it will do and looked at the file
    /// for the last time.
    ReplaceWhileReplacing,
    /// The same when a transaction has run, and the store has looked at the file for
    /// the last time before its `COMMIT`.
    ReplaceWhileCommitting,
    /// The log of the database is deleted at that moment.
    DeleteLogWhileCommitting,
    /// Changes how the other file takes the place, in all of these: not by being
    /// renamed, but the old one is deleted and the other copied to its name.
    ByDeletingAndCopying,
    /// The same: the other is copied over the old one, which stays the same file.
    ByCopyingOver,
    /// Another process has the file while a namespace is being prepared.
    PrepareBusy,
    /// Damage is met while a namespace is being prepared.
    PrepareErrs,
    /// The process dies in a recovery that is written down and has not touched
    /// anything yet.
    RecoveryPanicsAtTheStart,
    /// The process dies in a recovery, when one of the old files was moved aside
    /// or deleted and the others were not.
    RecoveryPanicsBetweenFiles,
    /// The process dies in a recovery, after the old files were moved aside.
    RecoveryPanicsHalfway,
    /// The process dies in a recovery, after the new file was put in place.
    RecoveryPanicsAtTheEnd,
    /// It cannot be written down that somebody is asked.
    Question,
    /// The next transaction fails before it commits.
    Write,
    /// The next commit is stored, but the store hears an error.
    CommitUnheard,
    /// The next commit is not stored, and the store hears an error.
    CommitLost,
    Rollback,
    /// The next read fails.
    Read,
    /// The next statement of a write finds damaged contents.
    Damage,
    /// The writer panics at the end of the next transaction.
    Panic,
    /// The next snapshot fails.
    Snapshot,
    /// The next snapshot is written but damaged.
    DamageSnapshot,
}

/// How often an armed fault strikes.
#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Times {
    Once,
    Always,
}

/// Shared by a test and the store it breaks.
#[derive(Clone, Debug, Default)]
pub struct Faults {
    #[cfg(any(test, feature = "testing"))]
    armed: std::sync::Arc<std::sync::Mutex<Vec<(Fault, Times)>>>,
}

#[cfg(any(test, feature = "testing"))]
impl Faults {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Fault, Times)>> {
        self.armed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Strike once.
    pub fn once(&self, fault: Fault) {
        self.lock().push((fault, Times::Once));
    }

    /// Strike every time, until cleared.
    pub fn always(&self, fault: Fault) {
        self.lock().push((fault, Times::Always));
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    /// It has not struck yet, or will again.
    pub fn is_armed(&self, fault: Fault) -> bool {
        self.lock().iter().any(|(armed, _)| *armed == fault)
    }
}

impl Faults {
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn strikes(&self, fault: Fault) -> bool {
        let mut armed = self.lock();
        let Some(index) = armed.iter().position(|(next, _)| *next == fault) else {
            return false;
        };
        if armed[index].1 == Times::Once {
            armed.remove(index);
        }
        true
    }

    #[cfg(not(any(test, feature = "testing")))]
    #[inline]
    pub(crate) fn strikes(&self, _: Fault) -> bool {
        false
    }

    pub(crate) fn fail(&self, fault: Fault) -> Result<(), EngineError> {
        if !self.strikes(fault) {
            return Ok(());
        }
        let message = format!("injected fault: {fault:?}");
        Err(match fault {
            Fault::CheckPanics
            | Fault::OpenPanics
            | Fault::RecoveryPanicsAtTheStart
            | Fault::RecoveryPanicsHalfway
            | Fault::RecoveryPanicsAtTheEnd => panic!("{message}"),
            Fault::Damage | Fault::CheckErrs | Fault::PrepareErrs => {
                EngineError::Unreadable(message)
            }
            Fault::PrepareBusy => EngineError::Busy,
            _ => EngineError::Other(message),
        })
    }

    /// Put the test's other file in the place of this one.
    pub(crate) fn replace(&self, fault: Fault, path: &Path) -> io::Result<()> {
        self.replace_one_of(fault, &[path])
    }

    /// The same for the one of them that has another file beside it.
    pub(crate) fn replace_one_of(&self, fault: Fault, paths: &[&Path]) -> io::Result<()> {
        if !self.strikes(fault) {
            return Ok(());
        }
        let other = |path: &&&Path| crate::files::beside(path, ".other").exists();
        let path = paths.iter().find(other).unwrap_or(&paths[0]);
        let other = crate::files::beside(path, ".other");
        let deletes = self.strikes(Fault::ByDeletingAndCopying);
        if !deletes && !self.strikes(Fault::ByCopyingOver) {
            return std::fs::rename(other, path);
        }
        if deletes {
            std::fs::remove_file(path)?;
        }
        std::fs::copy(&other, path)?;
        std::fs::remove_file(&other)
    }

    /// Overwrite the middle page of a file.
    pub(crate) fn damage(&self, fault: Fault, path: &Path) -> io::Result<()> {
        if self.strikes(fault) {
            damage_file(path)?;
        }
        Ok(())
    }
}

/// Overwrite one whole page in the middle of a database file.
pub fn damage_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    let pages = file.metadata()?.len() / 4096;
    file.write_all_at(&[0xa5; 4096], pages / 2 * 4096)?;
    file.sync_all()
}
