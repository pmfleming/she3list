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
//! A namespace that has a file to itself needs no write turn: one process has
//! that file open, and one thread of it writes. The read lock is needed there as
//! well, because of the snapshots. `VACUUM INTO` reads without a read
//! transaction (0.8.4), so the engine does not know that somebody needs the log,
//! and if it is emptied meanwhile, the snapshot is of several moments at once.
use crate::{
    engine::{self, Connection},
    error::EngineError,
    files::{self, Layout, Lock, Mark},
    written::LogNote,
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

/// Keep checkpoints away while reading. `Busy` when that takes too long, or when
/// `cancelled`.
pub(crate) fn reading(
    layout: &Layout,
    limit: Duration,
    cancelled: impl Fn() -> bool,
) -> Result<Lock, EngineError> {
    Lock::shared_within(&layout.readers(), limit, cancelled)?.ok_or(EngineError::Busy)
}

/// Empty the log if it has grown and there is a pause in the reading. The longer
/// it is, the longer this waits for one. Whether it was emptied.
fn shorten(
    connection: &Connection,
    layout: &Layout,
    note: Option<&LogNote>,
    limit: Duration,
) -> Result<bool, EngineError> {
    let patience = match emptying(files::length(&layout.log())) {
        Emptying::Leave => return Ok(false),
        Emptying::IfQuiet => Duration::from_millis(20),
        Emptying::Wait | Emptying::CloseEverywhere => limit,
    };
    empty(connection, layout, note, patience)
}

fn empty(
    connection: &Connection,
    layout: &Layout,
    note: Option<&LogNote>,
    limit: Duration,
) -> Result<bool, EngineError> {
    match Lock::exclusive_within(&layout.readers(), limit, || false)? {
        Some(_alone) => empty_noted(connection, layout, note).map(|()| true),
        None => Ok(false),
    }
}

/// Empty the log, and say so before and after.
pub(crate) fn empty_noted(
    connection: &Connection,
    layout: &Layout,
    note: Option<&LogNote>,
) -> Result<(), EngineError> {
    if let Some(note) = note {
        note.empties(connection)?;
    }
    engine::empty_log(connection)?;
    if let Some(note) = note {
        note.emptied(Mark::of(&layout.main()))?;
    }
    Ok(())
}

/// Leave no log behind when the store ends, if nobody is reading: whoever then
/// puts a backup in the place of the database has no log of the old one beside
/// it. Only for a file that no other process has open. Whether everything is in the
/// database now.
///
/// `gone`: the log has lost its name. What is only there is lost when the engine
/// closes it, but until then this saves it.
pub(crate) fn leave_no_log(
    connection: &Connection,
    layout: &Layout,
    note: Option<&LogNote>,
    gone: bool,
) -> Result<bool, EngineError> {
    if layout.only.is_none() {
        return Ok(false);
    }
    if !gone && files::length(&layout.log()) == 0 {
        return Ok(true);
    }
    empty(connection, layout, note, Duration::from_millis(100))
}

/// Move the log into the database if it has grown. If somebody is reading, it
/// may just grow on until the next write. Whether it was emptied.
pub(crate) fn tidy(
    connection: &Connection,
    layout: &Layout,
    note: Option<&LogNote>,
    limit: Duration,
) -> Result<bool, EngineError> {
    if emptying(files::length(&layout.log())) == Emptying::Leave {
        return Ok(false);
    }
    if layout.only.is_some() {
        return shorten(connection, layout, note, limit);
    }
    let (turn, unfinished) = match WriteTurn::take(layout, limit) {
        Err(EngineError::Busy) => return Ok(false),
        taken => taken?,
    };
    if unfinished {
        // The next writer cleans up, and that empties the log as well.
        return Ok(false);
    }
    // This looks again: somebody else may have done it in the meantime.
    let emptied = shorten(connection, layout, note, limit)?;
    turn.finish();
    Ok(emptied)
}
