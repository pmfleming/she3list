//! What the daemon says and refuses, as text.

/// Every message as it came off the socket of a real daemon, against a NetworkManager made
/// up for the tests, before its type came to this crate: a name, a tab and the text on
/// each line. Frozen: a change here is a change of the wire. The name begins with
/// `registry`, `reply`, `refusal`, `event` or `record`. Lines that begin with `# ` divide
/// it into the parts that the tests of the daemon record.
///
/// What differs from run to run was replaced: times, identities and the numbers of
/// requests. Networks, addresses and passphrases are invented.
pub const FROZEN_TEXT: &str = include_str!("../test_support/wire-v2.txt");

/// The names and texts of [`FROZEN_TEXT`].
pub fn frozen() -> impl Iterator<Item = (&'static str, &'static str)> {
    FROZEN_TEXT
        .lines()
        .filter(|line| !line.starts_with("# "))
        .filter_map(|line| line.split_once('\t'))
}

/// The words for states and kinds, most of which no message above has, and the numbers of
/// NetworkManager that they stand for. `words <type>` has all words of a type, `codes` and
/// `reasons` a list for each number.
///
/// They are those of the daemon of before it had these types: printed by it, or taken from its
/// source or from what it sent. Newer than that daemon is only what came with `daemon.logs`:
/// the type `LogLevel`, and `logs` in `ParameterKind` and in `ErrorOperation`.
pub const FROZEN_WORDS: &str = include_str!("../test_support/words-v2.txt");
