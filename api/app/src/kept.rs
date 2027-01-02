//! What the daemon keeps on disk, whether it can now, and the one question about it that only
//! this daemon has.
//!
//! The history has no snapshots, and most of what can happen to its file is nobody's decision:
//! a damaged one begins empty, and one that another process has comes back. But while nobody
//! knows whether the file can be read again, and something in it may still be shown, the person
//! chooses between waiting and beginning empty.
use crate::persistence::Persistence;
use serde::{Deserialize, Serialize};

/// The state of both databases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The preferences, with a question of their own, and the history as a part.
    pub databases: Persistence,
    /// There for as long as the person can choose what becomes of the history.
    pub history: Option<HistoryQuestion>,
}

/// The history cannot be read. While this is there nothing is recorded, and nobody is shown a
/// graph or an energy of the past.
///
/// It is the same question after a restart of the daemon. Nobody has to answer: the daemon waits
/// until [`Self::until_ms`] and begins empty then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryQuestion {
    /// Since when it cannot be read, in Unix milliseconds. An answer carries this number, and one
    /// for another question does nothing.
    pub since_ms: i64,
    pub why: Unreadable,
    /// When the history was last written, as the file system has it. The gap begins here.
    pub last_write_ms: i64,
    /// When nothing in it would be shown any more. The daemon gives it up soon after that,
    /// whatever was answered.
    pub until_ms: i64,
    /// A log was beside the history that belonged to another database, which is gone. It was
    /// deleted without having been read.
    pub log_deleted: bool,
    /// Since when the person has chosen to wait. Then there is nothing to ask, but it can still
    /// be answered with [`HistoryAnswer::BeginEmpty`]. `None`: nobody has answered yet.
    pub waits_since_ms: Option<i64>,
}

/// What the store found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unreadable {
    /// The engine fails on the file every time, and nobody knows whether anything is wrong with
    /// it.
    Unclear,
    /// The file is damaged, and it is not long since the one before it was replaced. So it may be
    /// the disk, and the file may be sound.
    DamagedAgain,
    /// The file is gone, and only one that belongs to it is left.
    Missing,
}

/// What the person chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryAnswer {
    /// Leave the file where it is. The daemon looks at it again and again.
    Wait,
    /// Delete it and begin an empty history, unless it can be read after all: it is looked at
    /// once more before.
    BeginEmpty,
}
