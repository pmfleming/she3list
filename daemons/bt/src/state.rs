//! The files where the daemon keeps what it has to know after a restart: the identities of
//! the devices, the policies, and what was on and connected. They are JSON until the job
//! "state into the store" takes them.
#![expect(
    clippy::disallowed_methods,
    reason = "the job \"state into the store\" takes these files away"
)]
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use shelllist_daemon_core::AtomicWritePolicy;

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path, description: &str) -> Result<Option<T>> {
    shelllist_daemon_core::read_json(path)
        .with_context(|| format!("read and decode {description} {}", path.display()))
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T, description: &str) -> Result<()> {
    shelllist_daemon_core::write_json_atomic(path, value, AtomicWritePolicy::PRIVATE)
        .with_context(|| format!("replace {description} {}", path.display()))
}
