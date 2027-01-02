//! The records that the update worker keeps, and the rules that they meet.
//!
//! The types are those of `update_api`, which also go over the sockets. Here is what only the
//! programs of the update daemon need of them: how a record is written and read, which one is
//! kept, and what two runs have in common. A record never allows an update.
use std::fmt;

use serde::{Serialize, de::DeserializeOwned};

pub mod pending;

mod history;
pub use history::{
    HISTORY_DAYS, HISTORY_LIMIT, HISTORY_MAX_BYTES, HISTORY_VERSION, MEANINGFUL_LIMIT,
    ROUTINE_DAYS, ROUTINE_LIMIT, problem_signature, retain, routine, title,
};
mod job;
pub use job::{JOB_MAX_BYTES, JOB_SCHEMA_VERSION, stale_superseded_at};
pub use update_api::runs::{
    ComponentResult, JobState, JobStatus, Lane, NotificationOwner, Outcome, Phase, RunRecord,
    valid_run_id,
};

/// A record breaks a rule, and is neither written nor believed.
#[derive(Debug)]
pub struct InvalidRecord(String);

impl fmt::Display for InvalidRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InvalidRecord {}

/// A record that is kept as JSON. Whoever writes it and whoever reads it use the same bound
/// and the same rules.
#[expect(
    clippy::disallowed_methods,
    reason = "a record is kept as JSON until \"state into the store\""
)]
pub trait Stored: Serialize + DeserializeOwned {
    /// What it is called when something is wrong with it.
    const WHAT: &'static str;
    const MAX_BYTES: usize;

    fn validate(&self) -> Result<(), InvalidRecord>;

    fn decode(bytes: &[u8]) -> Result<Self, InvalidRecord> {
        check_size::<Self>(bytes)?;
        let record: Self = serde_json::from_slice(bytes)
            .map_err(|_| InvalidRecord(format!("Malformed {}", Self::WHAT)))?;
        record.validate()?;
        Ok(record)
    }

    fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| InvalidRecord(format!("Cannot encode the {}", Self::WHAT)))?;
        check_size::<Self>(&bytes)?;
        Ok(bytes)
    }
}

fn check_size<T: Stored>(bytes: &[u8]) -> Result<(), InvalidRecord> {
    if bytes.len() > T::MAX_BYTES {
        return Err(InvalidRecord(format!(
            "The {} exceeds its size limit",
            T::WHAT
        )));
    }
    Ok(())
}
