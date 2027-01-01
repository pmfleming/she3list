//! What a method refuses that only it can refuse. What can happen to any call is in
//! [`Refused`](shelllist_daemon_core::socket::Refused), and so is a parameter that breaks a
//! rule.
//!
//! There are no sentences here. The shell writes the words.
use serde::{Deserialize, Serialize};

/// Why an action was not begun. None of these leaves anything behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotBegun {
    /// The application is not as it was at `expected_revision`. Read it again, and let the
    /// person decide again.
    Changed,
    /// This `request_id` was used before for something else.
    KeyUsed,
    /// This `request_id` was used before on another connection.
    KeyOfAnother,
    /// There is no workspace as `launch_target` asks for: temporary ones are switched off,
    /// or nobody is there to make one.
    NoWorkspace,
    /// The compositor does not say which workspace is the current one.
    CurrentUnknown,
    /// It cannot be written down that the application is about to be launched, and after a
    /// crash nobody would know of it.
    NotRecorded,
}

/// The daemon knows no operation of this name that was begun on this connection. It was
/// never there, it is too long ago, or it belongs to another connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoOperation {
    NotKnown,
}

/// Why there is no page of a history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoHistory {
    /// The history cannot be read now. `applications.persistence` says why.
    Unavailable,
    /// What the cursor stands at was changed or is gone. Begin again without a cursor.
    CursorOver,
}

/// Why nobody knows what used how much energy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoEnergy {
    /// The history cannot be read now. `applications.persistence` says why.
    Unavailable,
}

/// Why a preference was not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChanged {
    /// The application is not installed any more.
    NotInstalled,
    /// Only an application with a desktop entry of its own has this preference.
    NotForThis,
    /// Preferences cannot be stored now. `applications.persistence` says why.
    NotStored,
}
