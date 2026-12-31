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
//!
//! A namespace that has a file to itself needs neither. One process has that
//! file open, one thread of it writes, and Turso runs in its normal mode, whose
//! locks between the connections of one process are in memory and end with it.
use crate::{
    engine::{self, Connection},
    error::EngineError,
    files::{self, Layout, Lock},
};
use std::time::{Duration, Instant};
use store_logic::log::{Emptying, emptying};

/// The right to write. While it is held, the lock's file says so. If the holder
/// dies, or gives up without `finish`, the note stays and warns the next one.
#[derive(Debug)]
pub(crate) struct WriteTurn {
    /// `None` when no other process can write to the file.
    lock: Option<Lock>,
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
        Ok((Self { lock: Some(lock) }, unfinished))
    }

    /// The transaction has ended and its end is known.
    pub(crate) fn finish(self) {
        if let Some(lock) = self.lock
            && let Err(error) = lock.note(false)
        {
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
    if layout.only.is_some() {
        connection.set_busy_timeout(limit);
        engine::run(connection, "BEGIN IMMEDIATE", &[], None)?;
        return Ok(WriteTurn { lock: None });
    }
    let started = Instant::now();
    let left = || limit.saturating_sub(started.elapsed());
    let (turn, unfinished) = WriteTurn::take(layout, limit)?;
    if unfinished {
        clean_up(connection, layout, left())?;
    }
    connection.set_busy_timeout(left());
    engine::run(connection, "BEGIN IMMEDIATE", &[], None)?;
    Ok(turn)
}

/// A writer that died while committing leaves entries in the shared index that
/// make the engine of the next one panic, and removing them can hide committed
/// pages from readers (turso#9005). So nobody reads meanwhile. The caller has
/// the write turn.
fn clean_up(connection: &Connection, layout: &Layout, limit: Duration) -> Result<(), EngineError> {
    let _alone =
        Lock::exclusive_within(&layout.readers(), limit, || false)?.ok_or(EngineError::Busy)?;
    tracing::warn!("cleaning up after a writer that did not finish");
    connection.set_busy_timeout(limit);
    engine::run(connection, "BEGIN IMMEDIATE", &[], None)?;
    engine::run(connection, "ROLLBACK", &[], None)?;
    engine::empty_log(connection)
}

/// Clean up after a dead writer although there is nothing to write. A process
/// that wants to open the file waits for this (`session::open`).
pub(crate) fn relieve(
    connection: &Connection,
    layout: &Layout,
    limit: Duration,
) -> Result<(), EngineError> {
    // The note is also there while somebody is writing. Then there is no turn
    // to be had, and nothing to do.
    if layout.only.is_some() || !files::noted(&layout.turn())? {
        return Ok(());
    }
    let (turn, unfinished) = match WriteTurn::take(layout, Duration::ZERO) {
        Err(EngineError::Busy) => return Ok(()),
        taken => taken?,
    };
    if unfinished {
        clean_up(connection, layout, limit)?;
    }
    turn.finish();
    Ok(())
}

/// Keep checkpoints away while reading. In a file of its own the engine does.
pub(crate) fn reading(layout: &Layout, limit: Duration) -> Result<Option<Lock>, EngineError> {
    if layout.only.is_some() {
        return Ok(None);
    }
    let lock = Lock::shared_within(&layout.readers(), limit)?;
    lock.ok_or(EngineError::Busy).map(Some)
}

/// How long to wait for a pause in the reading before the log is emptied.
/// `None`: it may grow on.
fn patience(layout: &Layout, limit: Duration) -> Option<Duration> {
    match emptying(files::length(&layout.log())) {
        Emptying::Leave => None,
        Emptying::IfQuiet => Some(Duration::from_millis(20)),
        Emptying::Wait | Emptying::CloseEverywhere => Some(limit),
    }
}

/// Move the log into the database if it has grown. If somebody is reading, it
/// may just grow on until the next write.
pub(crate) fn tidy(
    connection: &Connection,
    layout: &Layout,
    limit: Duration,
) -> Result<(), EngineError> {
    let Some(limit_alone) = patience(layout, limit) else {
        return Ok(());
    };
    if layout.only.is_some() {
        connection.set_busy_timeout(limit_alone);
        return engine::empty_log(connection);
    }
    let (turn, unfinished) = match WriteTurn::take(layout, limit) {
        Err(EngineError::Busy) => return Ok(()),
        taken => taken?,
    };
    if unfinished {
        // The next writer cleans up, and that empties the log as well.
        return Ok(());
    }
    // Asked again: somebody else may have done it in the meantime.
    if let Some(patience) = patience(layout, limit)
        && let Some(_alone) = Lock::exclusive_within(&layout.readers(), patience, || false)?
    {
        engine::empty_log(connection)?;
    }
    turn.finish();
    Ok(())
}
