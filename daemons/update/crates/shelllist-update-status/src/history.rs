//! Bounded display-only run history. Never authorizes a deployment.
use crate::{InvalidRecord, JobState, JobStatus, Phase};
use serde::{Deserialize, Serialize};

pub const HISTORY_VERSION: u32 = 1;
pub const HISTORY_MAX_BYTES: usize = 64 * 1024;
pub const HISTORY_LIMIT: usize = 1000;
pub const HISTORY_DAYS: u64 = 90;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationOwner {
    #[default]
    Legacy,
    Desktop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentResult {
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub changed: bool,
    pub phase: String,
    pub error: Option<String>,
    pub incident: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub schema_version: u32,
    pub lane: String,
    pub notification_owner: NotificationOwner,
    pub job: JobStatus,
    pub components: Vec<ComponentResult>,
}

pub fn valid_run_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.len() <= 160
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
impl RunRecord {
    pub fn validate(&self) -> Result<(), InvalidRecord> {
        self.job.validate()?;
        if self.schema_version != HISTORY_VERSION
            || !valid_run_id(&self.job.id)
            || !["system", "ai-tools", "ai-tools-stale"].contains(&self.lane.as_str())
            || self.components.len() > 32
            || self.components.iter().any(|part| {
                part.name.trim().is_empty()
                    || part.name.len() > 128
                    || part.phase.is_empty()
                    || part.phase.len() > 64
                    || part.before.as_ref().is_some_and(|text| text.len() > 4096)
                    || part.after.as_ref().is_some_and(|text| text.len() > 4096)
                    || part.error.as_ref().is_some_and(|text| text.len() > 8192)
                    || part.incident.as_ref().is_some_and(|text| {
                        text.trim().is_empty()
                            || text.len() > 2048
                            || text.chars().any(char::is_control)
                    })
            })
            || self.job.started_at == 0
            || (self.job.status != JobState::Running && self.job.finished_at.is_none())
        {
            return Err(InvalidRecord("Invalid update history record".into()));
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, InvalidRecord> {
        if bytes.len() > HISTORY_MAX_BYTES {
            return Err(InvalidRecord("Update history record too large".into()));
        }
        let record: Self = serde_json::from_slice(bytes)
            .map_err(|_| InvalidRecord("Malformed update history record".into()))?;
        record.validate()?;
        Ok(record)
    }
    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)
            .map_err(|_| InvalidRecord("Cannot encode update history".into()))?;
        if bytes.len() > HISTORY_MAX_BYTES {
            return Err(InvalidRecord("Update history record too large".into()));
        }
        Ok(bytes)
    }
    pub fn outcome(&self) -> &'static str {
        match self.job.status {
            JobState::Running => "running",
            JobState::Interrupted => "interrupted",
            JobState::Failed => {
                if self.components.iter().any(|c| c.changed) {
                    "partial"
                } else {
                    "failed"
                }
            }
            JobState::Completed => match self.job.phase {
                Phase::Blocked | Phase::Stale => "blocked",
                Phase::Staged => "staged",
                Phase::Activated
                    if self.lane == "system" || self.components.iter().any(|c| c.changed) =>
                {
                    "activated"
                }
                Phase::Ready => "ready",
                Phase::Available => "available",
                Phase::Queued => "queued",
                Phase::Skipped => "skipped",
                Phase::Approved => "approved",
                Phase::Current | Phase::Activated => "current",
                _ => "completed",
            },
        }
    }
    pub fn title(&self) -> &'static str {
        match self.outcome() {
            "running" => "Update in progress",
            "activated" if self.lane != "system" => "AI tools updated",
            "activated" => "System update activated",
            "staged" => "System staged for next boot",
            "partial" => "Some tools updated; others need attention",
            "failed" => "Update failed",
            "interrupted" => "Update interrupted",
            "blocked" => "Update needs attention",
            "ready" => "Checked update ready",
            "available" => "Tool update available",
            "queued" => "System update queued",
            "skipped" => "Update skipped",
            "approved" => "Baseline approved",
            "current" => "Check completed — no changes",
            _ => "Update operation completed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ComponentResult, HISTORY_MAX_BYTES, JobState, Phase, RunRecord, valid_run_id};
    #[test]
    fn outcomes_require_actual_changes_and_never_promote_readiness_to_activation() {
        let mut record: RunRecord = serde_json::from_value(serde_json::json!({
            "schema_version":1,"lane":"ai-tools","notification_owner":"desktop","components":[],
            "job":{"schema_version":1,"id":"run-1","operation":"ai-update","status":"completed","phase":"activated",
            "started_at":1,"updated_at":2,"finished_at":2,"pid":1,"boot_id":"boot","process_start":"1","exit_code":0,"error":null}
        })).unwrap();
        assert_eq!(
            record.outcome(),
            "current",
            "an old activation is not a new change"
        );
        record.components.push(ComponentResult {
            name: "tool".into(),
            before: Some("1".into()),
            after: Some("2".into()),
            changed: true,
            phase: "activated".into(),
            error: None,
            incident: None,
        });
        assert_eq!(record.outcome(), "activated");
        record.job.status = JobState::Failed;
        assert_eq!(record.outcome(), "partial");
        record.job.status = JobState::Completed;
        for (phase, outcome) in [
            (Phase::Ready, "ready"),
            (Phase::Staged, "staged"),
            (Phase::Queued, "queued"),
        ] {
            record.job.phase = phase;
            assert_eq!(record.outcome(), outcome);
        }
        assert!(RunRecord::decode(&record.encode().unwrap()).is_ok());
        record.job.id = "../escape".into();
        assert!(record.encode().is_err());
        assert!(RunRecord::decode(&vec![b' '; HISTORY_MAX_BYTES + 1]).is_err());
    }

    #[test]
    fn component_incidents_are_optional_but_bounded_and_printable() {
        let mut record: RunRecord = serde_json::from_value(serde_json::json!({
            "schema_version":1,"lane":"ai-tools","notification_owner":"desktop",
            "job":{"schema_version":1,"id":"run-1","operation":"ai-update","status":"failed","phase":"blocked",
                "started_at":1,"updated_at":2,"finished_at":2,"pid":1,"boot_id":"boot","process_start":"1","exit_code":1,"error":null},
            "components":[{"name":"pi","phase":"failed","before":null,"after":null,"changed":false,"error":"build failed"}]
        })).unwrap();
        assert!(
            record.encode().is_ok(),
            "old records need no incident field"
        );
        for invalid in ["".into(), "bad\nkey".into(), "x".repeat(2049)] {
            record.components[0].incident = Some(invalid);
            assert!(record.encode().is_err());
        }
        record.components[0].incident = Some("pi:build:fingerprint".into());
        assert!(RunRecord::decode(&record.encode().unwrap()).is_ok());
    }

    #[test]
    fn ids_cannot_be_paths_or_arguments() {
        for id in ["", "../run", "a/b", "-", "bad\nrun"] {
            assert!(!valid_run_id(id));
        }
        assert!(valid_run_id("boot-123-456-789"));
    }
}
