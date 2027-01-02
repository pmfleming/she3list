//! What a method refuses that only it can refuse. What can happen to any call is in
//! [`Refused`](shelllist_daemon_core::socket::Refused), and so is a parameter that breaks a
//! rule.
//!
//! There are no sentences here. The shell writes the words.
use serde::{Deserialize, Serialize};

/// Why the history cannot be asked. Nothing was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoHistory {
    /// What is stored is no history, or not a whole one. Nothing is recorded, and it stays as
    /// it is until the person has decided about it. `error` of the settings says what is wrong.
    Damaged,
    /// It cannot be read or written now. Later it may be.
    Unavailable,
}

/// Why there is no page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPage {
    History(NoHistory),
    /// The history has changed since the page before, or that was too long ago, or the cursor
    /// is for another question. Begin again with the first page.
    CursorOver,
    /// The caller has asked for another text meanwhile, so nobody waits for this answer. Of
    /// two that are sent in the same moment it may be the newer one: ask again if this is still
    /// the text that is wanted.
    Superseded,
}

/// Why nothing can be said about an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoEntry {
    History(NoHistory),
    /// It is not in the history any more.
    Gone,
    /// It is not as it was at the revision that was given. Read it again, and let the person
    /// decide again.
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoThumbnail {
    Entry(NoEntry),
    /// The entry is no picture, or none that can be read.
    NoPicture,
}

/// Why nothing was done with an entry. Only `CopyLeft` leaves something behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotActed {
    Entry(NoEntry),
    /// This cannot be done with what is in the entry.
    NotForThis,
    /// The content is larger than the clipboard or the settings take.
    TooLarge {
        most: u64,
    },
    /// The entry names a file that is not there any more.
    FileGone,
    /// The entry names this file, but it is one of those that
    /// [`EntryDetails`](crate::model::EntryDetails) leaves out, so nobody has seen its name.
    FileLeftOut,
    /// There is nowhere to paste: see [`NoSession`].
    NoSession,
    /// The entry **is** deleted, but a copy of its content is left. The daemon tries again to
    /// remove it.
    CopyLeft,
}

/// Why entries were not deleted: then all of them are still there. Only after `CopyLeft`
/// they are gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotDeleted {
    Entry(NoEntry),
    /// The entries **are** deleted, but a copy of their content is left. The daemon tries
    /// again to remove it.
    CopyLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotEditable {
    Entry(NoEntry),
    /// It is no text, or more than [`MAX_TEXT_BYTES`](crate::MAX_TEXT_BYTES).
    NotForThis,
}

/// Why an edit was not saved. After `NoSession` the edit is still open. After everything else
/// it is over, and has to be begun again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSaved {
    Entry(NoEntry),
    /// There is no such edit on this connection: it was saved or given up already, or it is
    /// older than a minute.
    NoEdit,
    /// There is nowhere to paste: see [`NoSession`].
    NoSession,
    TooLarge {
        most: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotPublished {
    /// The content is larger than the clipboard or the settings take.
    TooLarge { most: u64 },
}

/// There is no such paste session on this connection that waits for this: it is unknown, too
/// old or ended, or the window was hidden already, and for `SessionWait` it was not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoSession {
    NotKnown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoScreenshot {
    /// Another interactive one is under way.
    OneRuns,
}

/// Why recording was not switched as it was asked. [`CaptureState`](crate::model::CaptureState)
/// says what is so now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSwitched {
    /// Nothing can be recorded without a history. Nothing has changed.
    History(NoHistory),
    /// The choice could not be stored. A pause holds all the same, but only until the daemon
    /// is started again.
    NotStored,
    /// The choice **is** stored, but recording does not follow it.
    NotFollowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotUpdated {
    /// The settings belong to the history. Nothing has changed.
    History(NoHistory),
    /// The settings **are** saved, but recording does not run as it should.
    /// [`CaptureState`](crate::model::CaptureState) says why.
    NotFollowed,
}

/// Why the history was not wiped. It is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotWiped {
    History(NoHistory),
    /// There is no such challenge on this connection: it was used already, or it is older
    /// than 30 seconds.
    ChallengeOver,
}

/// The daemon knows no operation of this name that was begun on this connection. It was
/// never there, it is too long ago, or it belongs to another connection. Nobody knows what
/// became of it, so do not do it again by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoOperation {
    NotKnown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotCancelled {
    /// The same as [`NoOperation::NotKnown`].
    NotKnown,
    /// It is over, or its result is being written at this moment. Its state says which.
    TooLate,
}
