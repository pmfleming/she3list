//! A state of a stream, and which one it is.
use serde::{Deserialize, Serialize};

/// The name of a state. Within one epoch a higher revision is newer. Every start of a daemon is
/// another epoch, and then the state is new whatever its revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub epoch: String,
    /// It counts the states of this stream from 1, also those that nobody was told of. So a gap is
    /// no loss: see [the crate](crate#state).
    pub revision: u64,
}

/// What a stream tells, and what a snapshot has of it: the same state has the same name in
/// both, and the answer of a method, which has no name, never stands for one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Published<T> {
    pub publication: Publication,
    pub state: T,
}

impl<T> Published<T> {
    /// A made-up one.
    #[must_use]
    pub fn example(state: T) -> Self {
        let publication = Publication {
            epoch: "example-epoch".into(),
            revision: 3,
        };
        Self { publication, state }
    }
}

impl<T> std::ops::Deref for Published<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.state
    }
}
