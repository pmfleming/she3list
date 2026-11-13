//! Bounded display-only run history. Never authorizes a deployment.
use crate::{InvalidRecord, JobState, JobStatus, Phase};
use serde::{Deserialize, Serialize};

pub const HISTORY_VERSION: u32 = 1;
pub const HISTORY_MAX_BYTES: usize = 64 * 1024;
pub const HISTORY_LIMIT: usize = 1000;
pub const HISTORY_DAYS: u64 = 90;
/// Routine no-change checks (timer runs that found nothing to do) arrive every
/// 15 minutes and used to fill the 1,000-run window within days. They keep a
/// short tail of their own instead, plus the newest one per lane as evidence of
/// the last check, and can no longer evict meaningful runs.
pub const ROUTINE_DAYS: u64 = 7;
pub const ROUTINE_LIMIT: usize = 96;
const LANES: usize = 3;
/// Meaningful runs fill the remainder: the total stays within `HISTORY_LIMIT`,
/// so every existing reader bound remains valid.
pub const MEANINGFUL_LIMIT: usize = HISTORY_LIMIT - ROUTINE_LIMIT - LANES;

/// One retention decision per non-live record, visited newest first. Shared by
/// the worker's store and file pruning and the session catalog so producer and
/// reader agree on exactly which runs exist.
pub struct Retention {
    now: u64,
    meaningful: usize,
    routine: usize,
    lanes: Vec<String>,
}
impl Retention {
    pub fn new(now: u64) -> Self {
        Self {
            now,
            meaningful: 0,
            routine: 0,
            lanes: Vec::new(),
        }
    }
    pub fn keep(&mut self, record: &RunRecord) -> bool {
        let at = record.job.finished_at.unwrap_or(record.job.started_at);
        if at < self.now.saturating_sub(HISTORY_DAYS * 86400) {
            return false;
        }
        if !record.routine() {
            self.meaningful += 1;
            return self.meaningful <= MEANINGFUL_LIMIT;
        }
        if !self.lanes.contains(&record.lane) {
            self.lanes.push(record.lane.clone());
            return true;
        }
        self.routine += 1;
        self.routine <= ROUTINE_LIMIT && at >= self.now.saturating_sub(ROUTINE_DAYS * 86400)
    }
}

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
    const WIRE: crate::WireFormat<Self> = crate::WireFormat {
        limit: HISTORY_MAX_BYTES,
        oversized: "Update history record too large",
        malformed: "Malformed update history record",
        encoding: "Cannot encode update history",
        validate: Self::validate,
    };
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
        Self::WIRE.decode(bytes)
    }
    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        Self::WIRE.encode(self)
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
    /// A clean, worker-scheduled check that changed nothing. Manual rebuilds,
    /// warnings, errors, incidents and any change are never routine.
    pub fn routine(&self) -> bool {
        self.job.status == JobState::Completed
            && matches!(self.outcome(), "current" | "skipped")
            && self.job.operation != "manual-rebuild"
            && self.job.error.is_none()
            && self
                .components
                .iter()
                .all(|c| !c.changed && c.error.is_none() && c.incident.is_none())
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
    use super::{HISTORY_MAX_BYTES, JobState, Phase, RunRecord, valid_run_id};
    fn record() -> RunRecord {
        serde_json::from_value(serde_json::json!({
            "schema_version":1,"lane":"ai-tools","notification_owner":"desktop","components":[],
            "job":{"schema_version":1,"id":"run-1","operation":"ai-update","status":"completed","phase":"activated",
            "started_at":1,"updated_at":2,"finished_at":2,"pid":1,"boot_id":"boot","process_start":"1","exit_code":0,"error":null}
        })).unwrap()
    }
    #[test]
    fn routine_checks_keep_a_short_tail_without_evicting_meaningful_runs() {
        use super::{HISTORY_DAYS, MEANINGFUL_LIMIT, ROUTINE_DAYS, ROUTINE_LIMIT, Retention};
        let day = 86400;
        let now = 200 * day;
        let at = |record: &mut RunRecord, finished: u64| {
            record.job.started_at = finished;
            record.job.finished_at = Some(finished);
        };
        let mut check = record(); // completed, no components: "current"
        assert!(check.routine());
        for (field, routine) in [("error", false), ("manual", false), ("skipped", true)] {
            let mut candidate = record();
            match field {
                "error" => candidate.job.error = Some("warning".into()),
                "manual" => candidate.job.operation = "manual-rebuild".into(),
                _ => candidate.job.phase = Phase::Skipped,
            }
            assert_eq!(candidate.routine(), routine, "{field}");
        }
        let mut changed = record();
        changed.components = serde_json::from_value(serde_json::json!([
            {"name":"tool","before":"1","after":"2","changed":true,"phase":"activated","error":null}
        ]))
        .unwrap();
        assert!(!changed.routine());

        // Newest first: a flood of recent routine checks, then meaningful runs.
        let mut retention = Retention::new(now);
        let mut kept_routine = 0;
        for index in 0..1000 {
            at(&mut check, now - index * 60);
            kept_routine += usize::from(retention.keep(&check));
        }
        assert_eq!(
            kept_routine,
            ROUTINE_LIMIT + 1,
            "budget plus newest per lane"
        );
        let mut kept = 0;
        for index in 0..MEANINGFUL_LIMIT as u64 + 5 {
            at(&mut changed, now - day - index);
            kept += usize::from(retention.keep(&changed));
        }
        assert_eq!(
            kept, MEANINGFUL_LIMIT,
            "routine runs never consumed this budget"
        );

        // Age limits: routine after ROUTINE_DAYS (except newest per lane), all after HISTORY_DAYS.
        let mut retention = Retention::new(now);
        at(&mut check, now - (ROUTINE_DAYS + 1) * day);
        assert!(
            retention.keep(&check),
            "newest routine check per lane is evidence"
        );
        assert!(!retention.keep(&check));
        check.lane = "ai-tools-stale".into();
        assert!(retention.keep(&check));
        at(&mut changed, now - (HISTORY_DAYS + 1) * day);
        assert!(!retention.keep(&changed));
    }

    #[test]
    fn outcomes_require_actual_changes_and_never_promote_readiness_to_activation() {
        let mut record = record();
        assert_eq!(
            record.outcome(),
            "current",
            "an old activation is not a new change"
        );
        record.components = serde_json::from_value(serde_json::json!([
            {"name":"tool","before":"1","after":"2","changed":true,"phase":"activated","error":null}
        ]))
        .unwrap();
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
        let mut record = record();
        record.components = serde_json::from_value(serde_json::json!([
            {"name":"pi","phase":"failed","before":null,"after":null,"changed":false,"error":"build failed"}
        ])).unwrap();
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
