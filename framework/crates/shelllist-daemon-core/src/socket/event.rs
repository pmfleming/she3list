//! What the daemon's frames carry besides an answer.
use serde::{Deserialize, Serialize};

use super::Refused;

/// The body of an `Event`.
///
/// The first event of a number is always `State` with the whole state. What follows a
/// `Missed` is the whole state again, also where a stream otherwise sends changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event<T> {
    State(T),
    /// This many events were not sent, because the reader was too slow.
    Missed(u64),
}

/// The body of an `Ended`: why nothing more comes for a number.
///
/// `E` is what the daemon may say about the part that was asked for, as in
/// [`Refused`]. A stream that refuses nothing of its own has [`Never`] there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ended<E> {
    /// The caller said `Stop`.
    Stopped,
    /// What was watched has come to its own end, such as an operation that is done. Its
    /// last event said how.
    Finished,
    /// The daemon is going away. Watch again when it is back.
    Closing,
    /// It never began, or it broke.
    Refused(Refused<E>),
}

/// No value at all: what a method refuses that has no refusals of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Never {}
