//! The contract as a file, and what the daemon says as text.

/// Every message as it came off the socket of a real daemon before its type came to this
/// crate, with a made-up BlueZ behind it: a name, a tab and the text on each line. Frozen: a
/// change here is a change of the wire. The name begins with `reply`, `event` or `error`,
/// then the method or stream.
///
/// What differs from run to run was replaced: identities by a number.
pub const FROZEN_TEXT: &str = include_str!("../test_support/wire-v2.txt");

/// The messages that no made-up BlueZ brings about, from inside the daemon.
pub const FROZEN_FORCED_TEXT: &str = include_str!("../test_support/wire-forced-v2.txt");

/// The names and texts of [`FROZEN_TEXT`] and [`FROZEN_FORCED_TEXT`].
pub fn frozen() -> impl Iterator<Item = (&'static str, &'static str)> {
    let lines = FROZEN_TEXT.lines().chain(FROZEN_FORCED_TEXT.lines());
    lines.filter_map(|line| line.split_once('\t'))
}

/// The published contract. It is changed by hand and on purpose, never to make a test pass.
pub const CONTRACT: &str = include_str!("../test_support/bt-api-v1.json");
