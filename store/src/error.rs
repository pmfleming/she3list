//! What can go wrong, in the terms a service can act on.
use store_logic::namespace::{Namespace, Refusal, State, Waiting};

/// Why a namespace cannot be used now. Live state must go on without it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the store is unavailable: {why:?}: {detail}")]
pub struct Unavailable {
    pub why: Why,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Not ready yet, or closed for now; it may come back by itself.
    Waiting(Waiting),
    /// Off until [`crate::Namespace::reopen`] or a restart.
    Disabled(Refusal),
    /// A write had an unknown outcome. Call [`crate::Namespace::reopen`], then
    /// read the data again before relying on it.
    Fenced,
    /// This store was never told about the namespace.
    NotRegistered,
    /// The store has been shut down.
    Stopped,
}

impl Unavailable {
    pub(crate) fn of(namespace: Namespace, detail: &str) -> Self {
        let why = match namespace.state {
            State::Waiting(waiting) => Why::Waiting(waiting),
            State::Disabled(refusal) => Why::Disabled(refusal),
            State::Fenced => Why::Fenced,
            // Usable states are never reported as unavailable.
            State::Ok | State::Degraded(_) => Why::Waiting(Waiting::Opening),
        };
        Self {
            why,
            detail: detail.to_owned(),
        }
    }

    pub(crate) fn stopped() -> Self {
        Self {
            why: Why::Stopped,
            detail: "the store was shut down".into(),
        }
    }
}

/// Why a write did not happen, or may not have.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WriteError {
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error("the write queue is full")]
    QueueFull,
    #[error("the write is larger than the namespace allows")]
    TooLarge,
    #[error("the write was dropped from a full queue to make room for newer ones")]
    Dropped,
    #[error("another process held the file's write lock for too long")]
    FileBusy,
    #[error("the transaction exceeded its time limit and was rolled back")]
    TimedOut,
    #[error("table {table} is at its limit of {limit} rows")]
    TableFull { table: String, limit: u64 },
    #[error("the statement is not allowed: {0}")]
    NotAllowed(String),
    #[error("a constraint refused the write: {0}")]
    Constraint(String),
    #[error("the write failed and was rolled back: {0}")]
    Failed(String),
    /// Never retry this blindly: the data may be there.
    #[error("nobody knows whether the write was stored: {0}")]
    Uncertain(String),
}

impl WriteError {
    /// Whether it is certain that nothing was stored.
    pub fn nothing_stored(&self) -> bool {
        !matches!(self, Self::Uncertain(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
    #[error("the read exceeded its time limit")]
    TimedOut,
    #[error("the file was busy for too long")]
    FileBusy,
    #[error("the statement is not allowed: {0}")]
    NotAllowed(String),
    /// Another process's namespace that does not exist yet.
    #[error("the namespace {0} does not exist in the database")]
    NoSuchNamespace(String),
    #[error("the namespace has schema version {found}, which this reader does not know")]
    SchemaVersion { found: u32 },
    #[error("the read failed: {0}")]
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// The daemon that wrote the old file is still running.
    #[error("the old database is still in use")]
    SourceInUse,
    #[error("the old database cannot be used: {0}")]
    Source(String),
    #[error(transparent)]
    Write(#[from] WriteError),
}

/// What the engine said, sorted by what the store must do about it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum EngineError {
    #[error("the file is busy")]
    Busy,
    #[error("the time limit passed")]
    TimedOut,
    /// The contents are damaged, or the engine lost its footing.
    #[error("{0}")]
    Unreadable(String),
    #[error("{0}")]
    Locked(String),
    #[error("{0}")]
    Constraint(String),
    #[error("{0}")]
    Other(String),
}

impl From<EngineError> for WriteError {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::Busy => Self::FileBusy,
            EngineError::TimedOut => Self::TimedOut,
            EngineError::Constraint(message) => Self::Constraint(message),
            EngineError::Unreadable(message)
            | EngineError::Locked(message)
            | EngineError::Other(message) => Self::Failed(message),
        }
    }
}

impl From<EngineError> for ReadError {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::Busy => Self::FileBusy,
            EngineError::TimedOut => Self::TimedOut,
            EngineError::Unreadable(message)
            | EngineError::Locked(message)
            | EngineError::Constraint(message)
            | EngineError::Other(message) => Self::Failed(message),
        }
    }
}
