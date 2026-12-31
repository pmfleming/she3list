//! What a person has to choose when a database cannot be opened. Plain values,
//! so that a service can send them over its socket and take the answer from there.
use crate::error::Unavailable;
use std::fmt;
use store_logic::recovery::Request;

/// Why a database cannot be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// There was a database, and it is gone.
    Missing,
    /// A complete check found damage, twice, or the file has no contents.
    Damaged,
    /// The engine fails on it every time. That proves nothing about the file:
    /// it may be damaged or perfectly sound. The store goes on trying by itself.
    Unclear,
    /// Another version of the engine wrote it, and this one cannot read it.
    /// Perhaps nothing is wrong with it, and going back to that version helps.
    OtherEngine,
}

/// A database that cannot be opened. Nothing happens to it until a person has
/// chosen, and until then the service goes on without it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    /// When this was found, in Unix milliseconds. It also names this finding:
    /// give it back with the answer, so that an answer that comes too late, or
    /// from an old dialog, does nothing.
    pub found_ms: i64,
    pub problem: Problem,
    /// What exactly the check or the engine said.
    pub detail: String,
    /// When the database was last written, if anything of it is left.
    pub last_write_ms: Option<i64>,
    /// When the newest snapshot that passed its check was taken. Restoring it
    /// loses everything written after that time. `None`: there is no good one.
    pub snapshot_ms: Option<i64>,
    /// Newer or not, snapshots that did not pass.
    pub bad_snapshots: usize,
    /// The namespace may keep nothing, so whatever replaces the database deletes
    /// it. Otherwise it is kept under another name.
    pub deletes: bool,
}

impl Broken {
    /// Whether this can be asked for. A snapshot has to be there; the other two
    /// are always possible.
    pub fn offers(&self, request: Request) -> bool {
        request != Request::RestoreSnapshot || self.snapshot_ms.is_some()
    }
}

impl fmt::Display for Broken {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snapshot = match self.snapshot_ms {
            Some(_) => "to restore the last good snapshot, to start empty or to try again",
            None => "to start empty or to try again; there is no good snapshot",
        };
        write!(
            out,
            "{}; nothing is changed until somebody chooses {snapshot}{}",
            self.detail,
            if self.deletes {
                "; replacing it deletes it"
            } else {
                ""
            }
        )
    }
}

/// Why a request was not carried out. After a restore or an empty start,
/// `StillBroken` and `Unavailable` do not say that the database is the old one:
/// [`crate::FileHealth::last_recovery`] says whether it was replaced. The others
/// mean that nothing was touched.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotDone {
    #[error("the database is in use; there is nothing to choose")]
    NotBroken,
    /// Ask [`crate::Namespace::broken`] again and show what it says now.
    #[error("the state of the database has changed since this question was asked")]
    Outdated,
    #[error("an earlier request is being carried out")]
    AlreadyAsked,
    #[error("there is no good snapshot to restore; the database stays as it is")]
    NoSnapshot,
    /// It was tried, and the database still cannot be opened.
    #[error("{0}")]
    StillBroken(Broken),
    /// There is no database for another reason, or the store has ended.
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
}
