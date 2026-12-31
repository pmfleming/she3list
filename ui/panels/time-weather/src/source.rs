//! Where the panel gets its cities from, and where its requests go.

use time_weather_core::seam::{Ask, News};

/// What stands behind the panel. The made-up daemon, [`crate::Pretend`], is one; the
/// connection to the real one will be another.
///
/// Times are in the panel's clock: milliseconds that only go up. A source on a socket
/// needs only [`Source::ask`], which hands the request to whoever writes to the
/// socket, and [`Source::utc`]; what arrives goes to [`crate::tell`].
pub trait Source {
    /// Something is wanted. Must not wait: the answer comes as [`News::Answer`], or as
    /// [`News::Found`] for a search.
    fn ask(&mut self, now: u64, ask: Ask);

    /// The clock on the wall at this moment, in milliseconds since 1970, UTC.
    fn utc(&self, now: u64) -> i64;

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
