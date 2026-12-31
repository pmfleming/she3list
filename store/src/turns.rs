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
use store_logic::log::{Emptying, emptying};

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
    if !files::noted(&layout.turn())? {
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

/// Keep every transaction away, in this process and in all others, while a new
/// connection is made. On 0.8.4 that can free the reader slots of the
/// connections this process has already: the engine then panics when such a
/// reader ends, and until then no checkpoint in another process sees it.
pub(crate) fn connecting(layout: &Layout, limit: Duration) -> Result<(Lock, Lock), EngineError> {
    let started = Instant::now();
    let turn = Lock::exclusive_within(&layout.turn(), limit, || false)?.ok_or(EngineError::Busy)?;
    let left = limit.saturating_sub(started.elapsed());
    let readers =
        Lock::exclusive_within(&layout.readers(), left, || false)?.ok_or(EngineError::Busy)?;
    Ok((turn, readers))
}

/// Keep checkpoints away while reading.
pub(crate) fn reading(layout: &Layout, limit: Duration) -> Result<Lock, EngineError> {
    Lock::shared_within(&layout.readers(), limit)?.ok_or(EngineError::Busy)
}

/// Move the log into the database if it has grown. If somebody is reading, it
/// may just grow on until the next write.
pub(crate) fn tidy(
    connection: &Connection,
    layout: &Layout,
    limit: Duration,
) -> Result<(), EngineError> {
    let wanted = || emptying(files::length(&layout.log()));
    if wanted() == Emptying::Leave {
        return Ok(());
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
    let patience = match wanted() {
        Emptying::Leave => None,
        Emptying::IfQuiet => Some(Duration::from_millis(20)),
        Emptying::Wait | Emptying::CloseEverywhere => Some(limit),
    };
    if let Some(patience) = patience
        && let Some(_alone) = Lock::exclusive_within(&layout.readers(), patience, || false)?
    {
        engine::empty_log(connection)?;
    }
    turn.finish();
    Ok(())
}
