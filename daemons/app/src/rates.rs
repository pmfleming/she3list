//! How often the usage of the applications is read, and how finely it is kept.
//!
//! Reading and keeping are two things: the figures are read for the live values, and the
//! history averages all readings of a stretch of time into one point. Everything that
//! uses energy counts on, so a rare reading loses nothing of it.
use std::time::Duration;

const SECOND: u64 = 1_000;

/// Between two readings while somebody asks or watches: the live values.
pub(crate) const ACTIVE_READING: Duration = Duration::from_secs(2);
/// Between two readings otherwise. A reading walks the page tables and the open files of
/// every application, so this decides what the daemon costs all day.
pub(crate) const BACKGROUND_READING: Duration = Duration::from_secs(60);
/// How long one question counts as asking.
pub(crate) const DEMAND: Duration = Duration::from_secs(15);

/// The time that one point of the history is about while somebody watches.
pub(crate) const WATCHED_POINT_MS: u64 = 15 * SECOND;
/// The same while nobody does: one reading makes one point.
pub(crate) const BACKGROUND_POINT_MS: u64 = 60 * SECOND;
/// The energy of an application is kept in minutes at either rate.
pub(crate) const ENERGY_POINT_MS: u64 = 60 * SECOND;
/// Two readings that are so close follow each other, and nothing lies between them. The
/// end of one comes from the clock on the wall and its length from another clock, so they
/// miss each other by a few milliseconds, or by more when the clock is set right. A
/// larger gap is one: nothing was measured there, and the history says so.
pub(crate) const READINGS_MEET_MS: u64 = 500;
/// Finished points wait so long in memory while nobody watches, because one transaction
/// for five minutes writes a fraction of what five do. A question about the past stores
/// them first. Whoever kills the daemon loses them.
pub(crate) const BACKGROUND_WAIT_MS: u64 = 300 * SECOND;

// The points of a minute add up to the minute at either rate.
const _: () = assert!(BACKGROUND_POINT_MS.is_multiple_of(WATCHED_POINT_MS));

/// How finely the history is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Rate {
    #[default]
    Background,
    Watched,
}

impl Rate {
    pub(crate) const fn point_ms(self) -> u64 {
        match self {
            Self::Background => BACKGROUND_POINT_MS,
            Self::Watched => WATCHED_POINT_MS,
        }
    }
}
