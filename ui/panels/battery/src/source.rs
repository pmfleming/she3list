//! Where the panel learns of the battery, and where its requests go.

use battery_core::seam::{Ask, News};

/// What stands behind the panel. The made-up daemon, [`crate::Pretend`], is one; the
/// connection to the real ones will be another.
///
/// `now` is the panel's clock: milliseconds that only go up. A source on a socket needs
/// only [`Source::ask`], which hands the request to whoever writes to the socket, and
/// the two clocks; what arrives goes to [`crate::tell`].
pub trait Source {
    /// Something is wanted. Must not wait: the answer comes as [`News::Answer`],
    /// [`News::Past`] or [`News::Used`].
    fn ask(&mut self, now: u64, ask: Ask);

    /// The clock on the wall at this moment, in milliseconds since 1970, UTC.
    fn utc(&self, now: u64) -> i64;

    /// How many minutes the clock of the owner is ahead of UTC at this moment.
    fn offset(&self, now: u64) -> i32;

    /// When the source itself has something to tell. A socket never has: it wakes the
    /// panel by [`crate::tell`].
    fn due(&self) -> Option<u64> {
        None
    }

    /// What it tells now.
    fn pass(&mut self, _now: u64) -> Vec<News> {
        Vec::new()
    }
}
