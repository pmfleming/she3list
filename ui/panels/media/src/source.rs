//! Where the panel gets its players from, and where its requests go.

use kit::picture::Picture;
use media_core::seam::{Ask, News};

/// What stands behind the panel. The made-up daemon, [`crate::Pretend`], is one; the
/// connection to the real one will be another.
///
/// Times are in the panel's clock: milliseconds that only go up. A source on a socket
/// needs only [`Source::ask`], which hands the request to whoever writes to the
/// socket, and [`Source::minute`]; what arrives goes to [`crate::tell`].
pub trait Source {
    /// Something is wanted. Must not wait: the answer comes as [`News::Answer`].
    fn ask(&mut self, now: u64, ask: Ask);

    /// The minute of the day, for the list of messages.
    fn minute(&self, now: u64) -> u32;

    /// The picture with this name, which is [`media_core::seam::Told::art`]. The panel
    /// asks once for each name.
    fn picture(&self, _: &str) -> Option<Picture> {
        None
    }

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
