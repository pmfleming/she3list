//! What a method refuses that only it can refuse. What can happen to any call is in
//! [`Refused`](shelllist_daemon_core::socket::Refused), and so is a parameter that breaks a
//! rule.
//!
//! There are no sentences here. The shell writes the words.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Why something was not begun or changed. None of it was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Busy {
    /// An inventory or a cleanup is under way, and there is only ever one. `storage.state`
    /// says which.
    Running,
}

/// Why nothing is removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotCleaned {
    /// An inventory or a cleanup is under way, and there is only ever one. `storage.state`
    /// says which.
    Running,
    /// The inventory that was looked at is not the one there is now. Show that one, and let
    /// the person decide again.
    PreviewChanged,
    /// No candidate of the inventory has this `project`, and nothing that an earlier cleanup has
    /// left.
    UnknownOwner { owner: PathBuf },
    /// Nothing can be removed here. `cannot_clean` of `storage.state` says why.
    CannotClean,
}
