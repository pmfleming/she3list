//! Public display data only. Never use this record to authorize applying an update.
use std::{
    fmt,
    path::{Component, PathBuf},
};

use serde::{Deserialize, Serialize};

pub mod actions;
pub mod api;
pub mod generations;
pub mod inputs;
pub mod pending;

mod history;
pub use history::{
    ComponentResult, HISTORY_DAYS, HISTORY_LIMIT, HISTORY_MAX_BYTES, HISTORY_VERSION,
    MEANINGFUL_LIMIT, NotificationOwner, ROUTINE_DAYS, ROUTINE_LIMIT, RunRecord, retain,
    valid_run_id,
};
mod job;
pub use job::{JOB_MAX_BYTES, JOB_SCHEMA_VERSION, JobState, JobStatus, Phase, stale_superseded_at};

pub const FILE_NAME: &str = "readiness.json";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub revision: String,
    pub source_hash: String,
    pub lock_hash: String,
    pub base_hash: String,
    pub created_at: u64,
    pub auto_apply: bool,
    /// Canonical absolute candidate path, not the mutable legacy `system` symlink.
    pub system: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readiness {
    pub schema_version: u32,
    /// Increments under the worker's existing exclusive state lock. Not a timestamp.
    pub generation: u64,
    pub ready: bool,
    pub candidate: Option<Candidate>,
}

#[derive(Debug)]
pub struct InvalidRecord(String);

impl fmt::Display for InvalidRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for InvalidRecord {}

// Each public DTO keeps its validation and diagnostics; byte bounds and JSON
// mechanics share one implementation so readers and writers cannot drift.
struct WireFormat<T> {
    limit: usize,
    oversized: &'static str,
    malformed: &'static str,
    encoding: &'static str,
    validate: fn(&T) -> Result<(), InvalidRecord>,
}
impl<T: Serialize + serde::de::DeserializeOwned> WireFormat<T> {
    fn check_size(&self, bytes: &[u8]) -> Result<(), InvalidRecord> {
        if bytes.len() > self.limit {
            return Err(InvalidRecord(self.oversized.into()));
        }
        Ok(())
    }
    fn decode(&self, bytes: &[u8]) -> Result<T, InvalidRecord> {
        self.check_size(bytes)?;
        let record =
            serde_json::from_slice(bytes).map_err(|_| InvalidRecord(self.malformed.into()))?;
        (self.validate)(&record)?;
        Ok(record)
    }
    fn encode(&self, record: &T) -> Result<Vec<u8>, InvalidRecord> {
        (self.validate)(record)?;
        let bytes = serde_json::to_vec(record).map_err(|_| InvalidRecord(self.encoding.into()))?;
        self.check_size(&bytes)?;
        Ok(bytes)
    }
}

impl Readiness {
    const WIRE: crate::WireFormat<Self> = crate::WireFormat {
        limit: MAX_BYTES,
        oversized: "Update readiness exceeds size limit",
        malformed: "Malformed update readiness record",
        encoding: "Cannot encode update readiness record",
        validate: Self::validate,
    };
    pub fn new(generation: u64, candidate: Option<Candidate>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            generation,
            ready: candidate.is_some(),
            candidate,
        }
    }

    pub fn validate(&self) -> Result<(), InvalidRecord> {
        let reject = |message: &str| Err(InvalidRecord(message.into()));
        if self.schema_version != SCHEMA_VERSION {
            return reject("Unsupported update readiness schema version");
        }
        if self.generation == 0 {
            return reject("Update readiness generation must be positive");
        }
        if self.ready != self.candidate.is_some() {
            return reject("Update readiness flag and candidate disagree");
        }
        let Some(candidate) = &self.candidate else {
            return Ok(());
        };
        if candidate.revision.trim().is_empty() {
            return reject("Update readiness revision is empty");
        }
        for hash in [
            &candidate.source_hash,
            &candidate.lock_hash,
            &candidate.base_hash,
        ] {
            if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return reject("Update readiness hash is not SHA-256");
            }
        }
        if !candidate.system.is_absolute()
            || candidate
                .system
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return reject("Update readiness system must be an absolute normalized path");
        }
        Ok(())
    }

    /// The worker's writer and bar's reader use the same bounded wire decoder.
    pub fn decode(bytes: &[u8]) -> Result<Self, InvalidRecord> {
        Self::WIRE.decode(bytes)
    }

    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        Self::WIRE.encode(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_BYTES, Readiness};
    use serde_json::{Value, json};

    #[test]
    fn readiness_wire_validation_and_bounds() -> Result<(), Box<dyn std::error::Error>> {
        let candidate = serde_json::from_value(json!({
            "revision":"revision", "source_hash":"a".repeat(64), "lock_hash":"b".repeat(64),
            "base_hash":"c".repeat(64), "created_at":1, "auto_apply":false,
            "system":"/nix/store/candidate"
        }))?;
        let good = Readiness::new(1, Some(candidate));
        let decode = |value: &Value| Readiness::decode(value.to_string().as_bytes());
        let mut extended = serde_json::to_value(&good).unwrap();
        extended["future_display_hint"] = true.into();
        extended["candidate"]["future_field"] = true.into();
        assert_eq!(decode(&extended)?, good);
        let empty = Readiness::new(1, None);
        assert_eq!(Readiness::decode(&empty.encode()?)?, empty);
        assert!(Readiness::decode(b"{").is_err());
        let mut padded = empty.encode()?;
        padded.resize(MAX_BYTES, b' ');
        assert!(Readiness::decode(&padded).is_ok());
        padded.push(b' ');
        let too_large = Readiness::WIRE.oversized;
        assert_eq!(
            Readiness::decode(&padded).unwrap_err().to_string(),
            too_large
        );
        let mut oversized = good.clone();
        oversized
            .candidate
            .as_mut()
            .ok_or("missing candidate")?
            .revision = "x".repeat(MAX_BYTES);
        assert_eq!(oversized.encode().unwrap_err().to_string(), too_large);
        for key in [
            "revision",
            "source_hash",
            "lock_hash",
            "base_hash",
            "created_at",
            "auto_apply",
            "system",
        ] {
            let mut partial = extended.clone();
            partial["candidate"]
                .as_object_mut()
                .ok_or("missing candidate object")?
                .remove(key);
            assert!(decode(&partial).is_err(), "{key}");
        }
        for (path, value) in [
            ("/schema_version", 2.into()),
            ("/generation", 0.into()),
            ("/ready", false.into()),
            ("/candidate", Value::Null),
            ("/candidate/revision", " ".into()),
            ("/candidate/source_hash", "g".repeat(64).into()),
            ("/candidate/lock_hash", "a".repeat(63).into()),
            ("/candidate/base_hash", "é".repeat(32).into()),
            ("/candidate/system", "relative".into()),
            ("/candidate/system", "/nix/store/../escape".into()),
        ] {
            let mut invalid = extended.clone();
            *invalid.pointer_mut(path).ok_or("missing fixture field")? = value;
            assert!(decode(&invalid).is_err(), "{path}");
        }
        Ok(())
    }
}
