//! Who may touch the shared file, and when.
//!
//! Turso's multi-process mode has locks of its own, but on 0.8.4 they are not
//! enough (DECISIONS.md, "Several processes on one file"). Two locks of ours
//! keep apart what it mixes up:
//!
//! * the *write turn*, exclusive: one opening or one write transaction. Without
//!   it, commits were lost when processes were killed and started again;
//! * the *read lock*: shared by everybody who reads, exclusive for emptying the
//!   log and for cleaning up after a dead writer. Without it, a checkpoint may
//!   overlook a reader in another process.
//!
//! Whoever needs both takes the write turn first.
use crate::{
    engine::{self, Connection},
    error::EngineError,
    files::{self, Layout, Lock},
};
use std::time::{Duration, Instant};

/// The log is emptied once it is longer than this.
const TIDY: u64 = 4 << 20;
/// From here on it is worth making writers wait for a pause in the reading.
const OVERDUE: u64 = 32 << 20;

/// The right to write. While it is held, the lock's file says so. If the holder
/// dies, or gives up without `finish`, the note stays and warns the next one.
#[derive(Debug)]
pub(crate) struct WriteTurn {
    lock: Lock,
}

impl WriteTurn {
    /// The turn, and whether the last holder left something unfinished.
    fn take(layout: &Layout, limit: Duration) -> Result<(Self, bool), EngineError> {
        let lock =
            Lock::exclusive_within(&layout.turn(), limit, || false)?.ok_or(EngineError::Busy)?;
        let unfinished = lock.noted()?;
        if !unfinished {
            lock.note(true)?;
        }
        Ok((Self { lock }, unfinished))
    }

    /// The transaction has ended and its end is known.
    pub(crate) fn finish(self) {
        if let Err(error) = self.lock.note(false) {
            tracing::warn!(%error, "the write turn could not be marked as finished");
        }
    }
}

/// Take the write turn and begin a transaction, waiting at most `limit` for
/// other processes.
pub(crate) fn begin(
    connection: &Connection,
    layout: &Layout,
    limit: Duration,
) -> Result<WriteTurn, EngineError> {
    let started = Instant::now();
    let left = || limit.saturating_sub(started.elapsed());
    let (turn, unfinished) = WriteTurn::take(layout, limit)?;
    if unfinished {
        // A writer that died while committing leaves entries in the shared
        // index that make the engine of the next one panic, and removing them
        // can hide committed pages from readers (turso#9005). So nobody reads
        // meanwhile.
        let _alone = Lock::exclusive_within(&layout.readers(), left(), || false)?
            .ok_or(EngineError::Busy)?;
        tracing::warn!("cleaning up after a writer that did not finish");
        connection.set_busy_timeout(left());
        engine::run(connection, "BEGIN IMMEDIATE", &[], None)?;
        engine::run(connection, "ROLLBACK", &[], None)?;
        engine::empty_log(connection)?;
    }
    connection.set_busy_timeout(left());
    engine::run(connection, "BEGIN IMMEDIATE", &[], None)?;
    Ok(turn)
}

/// Keep checkpoints away while reading.
pub(crate) fn reading(layout: &Layout, limit: Duration) -> Result<Lock, EngineError> {
    Lock::shared_within(&layout.readers(), limit)?.ok_or(EngineError::Busy)
}

/// Move the log into the database if it has grown and nobody is reading. If
/// somebody is, the log just grows on until the next write.
pub(crate) fn tidy(
    connection: &Connection,
    layout: &Layout,
    limit: Duration,
) -> Result<(), EngineError> {
    if files::length(&layout.log()) < TIDY {
        return Ok(());
    }
    let (turn, unfinished) = match WriteTurn::take(layout, limit) {
        Err(EngineError::Busy) => return Ok(()),
        taken => taken?,
    };
    // Somebody else may have done it in the meantime.
    let length = files::length(&layout.log());
    let patience = if length < OVERDUE {
        Duration::from_millis(20)
    } else {
        limit
    };
    if length >= TIDY
        && !unfinished
        && let Some(_alone) = Lock::exclusive_within(&layout.readers(), patience, || false)?
    {
        engine::empty_log(connection)?;
    }
    if !unfinished {
        turn.finish();
    }
    Ok(())
}
