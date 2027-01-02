//! What a person has to choose when a database cannot be opened. Plain values,
//! so that a service can send them over its socket and take the answer from there.
use crate::error::Unavailable;
use std::fmt;
use store_logic::recovery::{self, Copies, Request};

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
    /// The log beside it is not its own, so nothing was read: neither the log nor the
    /// database. [`crate::Namespace::go_on_without_log`] sets the log aside and looks at the
    /// database by itself. The store goes on looking, in case somebody takes the log away.
    /// For a person it is the same as `Unclear`, and [`Broken::detail`] says what it is.
    ForeignLog,
    /// Only its log is missing: a complete check has found the database itself
    /// sound. The changes since [`Broken::last_write_ms`] are gone, and
    /// [`Request::TryAgain`] goes on without them. The store goes on looking, in
    /// case somebody puts the log back.
    MissingLog,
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
    /// it. Otherwise it is kept under another name, unless a person chooses
    /// [`Request::DeleteAndStartEmpty`].
    pub deletes: bool,
    /// What is kept beside the database, and so what there is to choose.
    pub copies: Copies,
}

impl Broken {
    /// Everything that can be asked for, in the order in which to show it.
    /// Anything else is refused, and changes nothing.
    pub fn choices(&self) -> Vec<Request> {
        let all = [
            Request::RestoreSnapshot,
            Request::StartEmpty,
            Request::DeleteAndStartEmpty,
            Request::TryAgain,
        ];
        all.into_iter()
            .filter(|request| self.offers(*request))
            .collect()
    }

    /// Whether this can be asked for.
    pub fn offers(&self, request: Request) -> bool {
        recovery::offers(self.copies, self.snapshot_ms.is_some(), request)
    }

    /// What a request does, in words.
    fn words(&self, request: Request) -> &'static str {
        match request {
            Request::RestoreSnapshot => "to restore the last good snapshot",
            Request::StartEmpty if self.copies == Copies::AskEachTime => {
                "to start empty and keep the old file under another name"
            }
            Request::StartEmpty => "to start empty",
            Request::DeleteAndStartEmpty => "to start empty and delete the old file",
            Request::TryAgain => "to try again",
        }
    }
}

impl fmt::Display for Broken {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{}; nothing is changed until somebody chooses ",
            self.detail
        )?;
        let choices = self.choices();
        for (index, request) in choices.iter().enumerate() {
            let between = match index {
                0 => "",
                _ if index + 1 == choices.len() => " or ",
                _ => ", ",
            };
            write!(out, "{between}{}", self.words(*request))?;
        }
        if self.snapshot_ms.is_none() {
            out.write_str("; there is no good snapshot")?;
        }
        if self.deletes {
            out.write_str("; replacing it deletes it")?;
        }
        Ok(())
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
    /// Not one of [`Broken::choices`]: whether a database is deleted is not left
    /// to the person here.
    #[error("that is not one of the choices for this database; it stays as it is")]
    NotOffered,
    /// It was tried, and the database still cannot be opened.
    #[error("{0}")]
    StillBroken(Broken),
    /// There is no database for another reason, or the store has ended.
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
}
