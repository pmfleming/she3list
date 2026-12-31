//! Where the panel gets its devices and programs from, and where its requests go.

use audio_core::seam::{Ask, News};
use audio_core::text::Text;

/// Something outside the panel that it can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outside {
    /// The full mixer, which is another program.
    Mixer,
    /// The Bluetooth panel, at the device with this key.
    Bluetooth(Text),
}

/// What stands behind the panel. The made-up daemon, [`crate::Pretend`], is one; the
/// connection to the real one will be another.
///
/// Times are in the panel's clock: milliseconds that only go up. A source on a socket
/// needs only [`Source::ask`], which hands the request to whoever writes to the
/// socket, and the two clocks; what arrives goes to [`crate::tell`].
pub trait Source {
    /// Something is wanted. Must not wait: the answer comes as [`News::Answer`].
    fn ask(&mut self, now: u64, ask: Ask);

    /// The clock on the wall at this moment, in milliseconds since 1970, UTC.
    fn utc(&self, now: u64) -> i64;

    /// The minute of the day on that clock where the owner is, for the list of messages.
    fn minute(&self, now: u64) -> u32;

    /// Opens something that is not the panel's. `false` if nobody can.
    fn open(&mut self, _: Outside) -> bool {
        false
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
