//! Public display data only. Never use this record to authorize applying an update.
use std::{
    fmt,
    path::{Component, PathBuf},
};

use serde::{Deserialize, Serialize};

mod history;
pub use history::{
    ComponentResult, HISTORY_DAYS, HISTORY_LIMIT, HISTORY_MAX_BYTES, HISTORY_VERSION,
    NotificationOwner, RunRecord, valid_run_id,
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

impl Readiness {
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
        if bytes.len() > MAX_BYTES {
            return Err(InvalidRecord("Update readiness exceeds size limit".into()));
        }
        let record: Self = serde_json::from_slice(bytes)
            .map_err(|_| InvalidRecord("Malformed update readiness record".into()))?;
        record.validate()?;
        Ok(record)
    }

    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| InvalidRecord("Cannot encode update readiness record".into()))?;
        if bytes.len() > MAX_BYTES {
            return Err(InvalidRecord("Update readiness exceeds size limit".into()));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::{Candidate, MAX_BYTES, Readiness};

    #[test]
    fn additive_fields_within_v1_are_compatible_but_required_candidate_fields_are_not_optional() {
        let good = Readiness::new(
            1,
            Some(Candidate {
                revision: "revision".into(),
                source_hash: "a".repeat(64),
                lock_hash: "b".repeat(64),
                base_hash: "c".repeat(64),
                created_at: 1,
                auto_apply: false,
                system: "/nix/store/candidate".into(),
            }),
        );
        let mut extended = serde_json::to_value(&good).unwrap();
        extended["future_display_hint"] = true.into();
        extended["candidate"]["future_field"] = true.into();
        assert_eq!(
            Readiness::decode(&serde_json::to_vec(&extended).unwrap()).unwrap(),
            good
        );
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
            partial["candidate"].as_object_mut().unwrap().remove(key);
            assert!(
                Readiness::decode(&serde_json::to_vec(&partial).unwrap()).is_err(),
                "{key}"
            );
        }
        for (key, value) in [
            ("revision", " ".into()),
            ("source_hash", "g".repeat(64)),
            ("lock_hash", "a".repeat(63)),
            ("base_hash", "é".repeat(32)),
            ("system", "relative".into()),
            ("system", "/nix/store/../escape".into()),
        ] {
            let mut invalid = extended.clone();
            invalid["candidate"][key] = value.into();
            assert!(
                Readiness::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
                "{key}"
            );
        }
    }

    #[test]
    fn rejects_unknown_versions_partial_candidates_and_inconsistent_readiness() {
        let empty = Readiness::new(1, None);
        assert_eq!(Readiness::decode(&empty.encode().unwrap()).unwrap(), empty);
        for value in [
            serde_json::json!({"schema_version": 2, "generation": 1, "ready": false, "candidate": null}),
            serde_json::json!({"schema_version": 1, "generation": 0, "ready": false, "candidate": null}),
            serde_json::json!({"schema_version": 1, "generation": 1, "ready": true, "candidate": null}),
            serde_json::json!({"schema_version": 1, "generation": 1, "ready": true, "candidate": {"revision": "partial"}}),
        ] {
            assert!(Readiness::decode(&serde_json::to_vec(&value).unwrap()).is_err());
        }
        assert!(Readiness::decode(b"{").is_err());
        assert!(Readiness::decode(&vec![b' '; MAX_BYTES + 1]).is_err());
    }
}
