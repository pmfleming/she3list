//! The five session daemons. Each has a socket of its own, and nothing of it is on a bus but
//! what programs of other makers ask for.
#[cfg(test)]
#[path = "../../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;

pub(crate) mod activity;
pub(crate) mod compositor;
pub(crate) mod notifications;
pub(crate) mod power;
pub(crate) mod status;
mod tasks;
pub(crate) mod work;
