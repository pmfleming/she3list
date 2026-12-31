//! The contract as a file, and what the daemon says as text.
use serde_json::{Value, json};

/// Every message as it came off the socket of a real daemon before its type came to this
/// crate: a name, a tab and the text on each line. Frozen: a change here is a change of
/// the wire. The name begins with `reply`, `event` or `error`, then the method or stream.
///
/// What differs from run to run was replaced: identities by a number, and the second in
/// which a cursor expires.
pub const FROZEN_TEXT: &str = include_str!("../test_support/wire-v2.txt");

/// The names and texts of [`FROZEN_TEXT`].
pub fn frozen() -> impl Iterator<Item = (&'static str, &'static str)> {
    FROZEN_TEXT.lines().filter_map(|line| line.split_once('\t'))
}

pub fn contract_fixture() -> serde_json::Result<Value> {
    let mut fixture =
        shelllist_daemon_core::load_fixture(include_str!("../test_support/clip-api-v1.json"))?;
    fixture["version"] = json!(crate::VERSION);
    fixture["registry"] = crate::registry();
    Ok(fixture)
}
