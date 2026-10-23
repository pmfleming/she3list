//! Public job projection shared by the finite worker and read-only shell.
use crate::InvalidRecord;
use serde::{Deserialize, Serialize};

pub const JOB_SCHEMA_VERSION: u32 = 1;
pub const JOB_MAX_BYTES: usize = 16 * 1024;

macro_rules! wire_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
        pub enum $name { $(#[serde(rename = $wire)] $variant),+ }
        impl $name { pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $wire),+ } } }
    };
}
wire_enum!(Phase {
    Starting => "starting", Checking => "checking", Building => "building",
    Verifying => "verifying", Staging => "staging", Staged => "staged",
    Recovering => "recovering", Approved => "approved", Blocked => "blocked",
    Queued => "queued", Ready => "ready", Current => "current",
    Activated => "activated", Available => "available", Skipped => "skipped", Stale => "stale",
});
wire_enum!(JobState {
    Running => "running", Completed => "completed", Interrupted => "interrupted", Failed => "failed",
});

/// Display-only reconciliation. A successful update supersedes a stale warning
/// only when both terminal timestamps are known and it is at least as recent.
/// Readers keep the original records on disk; this never authorizes an update.
pub fn stale_superseded_at(
    update_status: &str,
    update_phase: &str,
    update_finished_at: Option<u64>,
    stale_phase: &str,
    stale_finished_at: Option<u64>,
) -> Option<u64> {
    let (fresh, stale) = (update_finished_at?, stale_finished_at?);
    (update_status == JobState::Completed.as_str()
        && matches!(update_phase, "activated" | "current")
        && stale_phase == Phase::Stale.as_str()
        && fresh >= stale)
        .then_some(fresh)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobStatus {
    pub schema_version: u32,
    pub id: String,
    pub operation: String,
    pub status: JobState,
    pub phase: Phase,
    pub started_at: u64,
    pub updated_at: u64,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub pid: u32,
    pub boot_id: String,
    pub process_start: String,
    pub error: Option<String>,
}
impl JobStatus {
    pub fn decode(bytes: &[u8]) -> Result<Self, InvalidRecord> {
        if bytes.len() > JOB_MAX_BYTES {
            return Err(InvalidRecord("Worker status exceeds size limit".into()));
        }
        let record: Self = serde_json::from_slice(bytes)
            .map_err(|_| InvalidRecord("Malformed worker status".into()))?;
        record.validate()?;
        Ok(record)
    }
    pub fn validate(&self) -> Result<(), InvalidRecord> {
        if self.schema_version != JOB_SCHEMA_VERSION {
            return Err(InvalidRecord(
                "Unsupported update-worker status version".into(),
            ));
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| InvalidRecord("Cannot encode worker status".into()))?;
        if bytes.len() > JOB_MAX_BYTES {
            return Err(InvalidRecord("Worker status exceeds size limit".into()));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::stale_superseded_at;

    #[test]
    fn only_a_known_success_at_least_as_recent_supersedes_stale() {
        for phase in ["current", "activated"] {
            assert_eq!(
                stale_superseded_at("completed", phase, Some(10), "stale", Some(10)),
                Some(10)
            );
            assert_eq!(
                stale_superseded_at("completed", phase, Some(11), "stale", Some(10)),
                Some(11)
            );
            assert_eq!(
                stale_superseded_at("completed", phase, Some(9), "stale", Some(10)),
                None
            );
        }
        for (status, phase, fresh, stale_phase, stale) in [
            ("running", "current", Some(11), "stale", Some(10)),
            ("failed", "current", Some(11), "stale", Some(10)),
            ("interrupted", "current", Some(11), "stale", Some(10)),
            ("completed", "available", Some(11), "stale", Some(10)),
            ("completed", "current", None, "stale", Some(10)),
            ("completed", "current", Some(11), "stale", None),
            ("completed", "current", Some(11), "blocked", Some(10)),
        ] {
            assert_eq!(
                stale_superseded_at(status, phase, fresh, stale_phase, stale),
                None
            );
        }
    }
}
