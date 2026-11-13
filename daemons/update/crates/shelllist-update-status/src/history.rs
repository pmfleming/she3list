//! Bounded display-only run history. Never authorizes a deployment.
use crate::{InvalidRecord, JobState, JobStatus, Phase};
use serde::{Deserialize, Serialize};

pub const HISTORY_VERSION: u32 = 1;
pub const HISTORY_MAX_BYTES: usize = 64 * 1024;
pub const HISTORY_LIMIT: usize = 1000;
pub const HISTORY_DAYS: u64 = 90;
/// Quiet runs keep a short tail of their own and can no longer evict meaningful
/// runs from the bounded window. Quiet means a routine no-change check (timer
/// runs every 15 minutes that found nothing to do) or the middle of a streak of
/// identical problems (an hourly catch-up blocked for the same reason, a tool
/// failing the same way every 15 minutes). A streak keeps its first and latest
/// occurrence as meaningful runs; each lane keeps its newest routine check.
pub const ROUTINE_DAYS: u64 = 7;
pub const ROUTINE_LIMIT: usize = 96;
const LANES: usize = 3;
/// Meaningful runs fill the remainder: the total stays within `HISTORY_LIMIT`,
/// so every existing reader bound remains valid.
pub const MEANINGFUL_LIMIT: usize = HISTORY_LIMIT - ROUTINE_LIMIT - LANES;

/// Retention decisions for non-live records ordered newest first. Shared by the
/// worker store and history-file pruning and by the session catalog, so the
/// producer and reader agree on exactly which runs exist.
pub fn retain(records: &[&RunRecord], now: u64) -> Vec<bool> {
    let repeats = streak_middles(records);
    let mut budget = Budget {
        now,
        meaningful: 0,
        quiet: 0,
        lanes: Vec::new(),
    };
    records
        .iter()
        .zip(repeats)
        .map(|(record, repeat)| budget.keep(record, repeat))
        .collect()
}

/// Problem runs whose newer and older neighbours of the same lane and
/// operation failed identically. Streak endpoints are never middles.
fn streak_middles(records: &[&RunRecord]) -> Vec<bool> {
    let mut by_job: std::collections::HashMap<(&str, &str), Vec<usize>> = Default::default();
    for (index, record) in records.iter().enumerate() {
        by_job
            .entry((record.lane.as_str(), record.job.operation.as_str()))
            .or_default()
            .push(index);
    }
    let signatures: Vec<_> = records.iter().map(|r| r.problem_signature()).collect();
    let mut middles = vec![false; records.len()];
    for indices in by_job.values() {
        for window in indices.windows(3) {
            let [newer, this, older] = [window[0], window[1], window[2]];
            middles[this] = signatures[this].is_some()
                && signatures[this] == signatures[newer]
                && signatures[this] == signatures[older];
        }
    }
    middles
}

struct Budget {
    now: u64,
    meaningful: usize,
    quiet: usize,
    lanes: Vec<String>,
}
impl Budget {
    fn keep(&mut self, record: &RunRecord, repeat: bool) -> bool {
        let at = record.job.finished_at.unwrap_or(record.job.started_at);
        if at < self.now.saturating_sub(HISTORY_DAYS * 86400) {
            return false;
        }
        let routine = record.routine();
        if !routine && !repeat {
            self.meaningful += 1;
            return self.meaningful <= MEANINGFUL_LIMIT;
        }
        if routine && !self.lanes.contains(&record.lane) {
            self.lanes.push(record.lane.clone());
            return true;
        }
        self.quiet += 1;
        self.quiet <= ROUTINE_LIMIT && at >= self.now.saturating_sub(ROUTINE_DAYS * 86400)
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
    /// What makes two problem runs "the same problem": outcome, the first line
    /// of the job error, and each failed component with its incident.
    /// `None` for runs that are not problems.
    pub fn problem_signature(&self) -> Option<String> {
        let outcome = self.outcome();
        if !matches!(outcome, "failed" | "partial" | "blocked" | "interrupted") {
            return None;
        }
        let mut signature = format!(
            "{outcome}\n{}",
            self.job
                .error
                .as_deref()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
        );
        for part in &self.components {
            if part.error.is_some() || part.incident.is_some() || part.phase == "failed" {
                signature.push_str(&format!(
                    "\n{}:{}:{}",
                    part.name,
                    part.phase,
                    part.incident.as_deref().unwrap_or_default()
                ));
            }
        }
        Some(signature)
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
        use super::{HISTORY_DAYS, MEANINGFUL_LIMIT, ROUTINE_DAYS, ROUTINE_LIMIT, retain};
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
        let mut records = Vec::new();
        for index in 0..1000 {
            at(&mut check, now - index * 60);
            records.push(check.clone());
        }
        for index in 0..MEANINGFUL_LIMIT as u64 + 5 {
            at(&mut changed, now - day - index);
            records.push(changed.clone());
        }
        let plan = retain(&records.iter().collect::<Vec<_>>(), now);
        let kept = |range: std::ops::Range<usize>| plan[range].iter().filter(|k| **k).count();
        assert_eq!(
            kept(0..1000),
            ROUTINE_LIMIT + 1,
            "budget plus newest per lane"
        );
        assert_eq!(
            kept(1000..plan.len()),
            MEANINGFUL_LIMIT,
            "routine runs never consumed this budget"
        );

        // Age limits: routine after ROUTINE_DAYS (except newest per lane), all after HISTORY_DAYS.
        at(&mut check, now - (ROUTINE_DAYS + 1) * day);
        let mut stale = check.clone();
        stale.lane = "ai-tools-stale".into();
        let mut ancient = changed.clone();
        at(&mut ancient, now - (HISTORY_DAYS + 1) * day);
        let records = [&check, &check, &stale, &ancient];
        assert_eq!(
            retain(&records, now),
            [true, false, true, false],
            "newest per lane is evidence"
        );
    }

    #[test]
    fn identical_problem_streaks_keep_their_first_and_latest_occurrence() {
        use super::{ROUTINE_DAYS, retain};
        let day = 86400;
        let now = 200 * day;
        let failure = |finished: u64, error: &str| {
            let mut run = record();
            run.job.status = JobState::Failed;
            run.job.error = Some(format!("{error}\ndetails {finished}"));
            run.job.started_at = finished;
            run.job.finished_at = Some(finished);
            run
        };
        // Newest first: 6 identical failures, a different one, then 3 more of the first.
        let mut runs: Vec<_> = (0..6)
            .map(|i| failure(now - i * 900, "pi: build failed"))
            .collect();
        runs.push(failure(now - 6 * 900, "pi: HTTP 504"));
        runs.extend((7..10).map(|i| failure(now - i * 900, "pi: build failed")));
        // Another operation interleaved never breaks or joins this streak.
        let mut other = failure(now - 2 * 900 - 1, "pi: build failed");
        other.job.operation = "ai-stale".into();
        runs.insert(3, other);
        let refs: Vec<_> = runs.iter().collect();
        let middles = super::streak_middles(&refs);
        let ids: Vec<_> = middles
            .iter()
            .enumerate()
            .filter(|(_, m)| **m)
            .map(|(i, _)| i)
            .collect();
        // Indices: 0,1,2,[3=other],4,5,6 identical; 7 differs; 8,9,10 identical.
        assert_eq!(
            ids,
            [1, 2, 4, 5, 9],
            "endpoints, the different run and the other job stay meaningful"
        );
        // Middles are quiet: retained only within the short window.
        assert!(retain(&refs, now).iter().all(|k| *k));
        let later = now + (ROUTINE_DAYS + 1) * day;
        let plan = retain(&refs, later);
        assert_eq!(
            plan,
            [
                true, false, false, true, false, false, true, true, true, false, true
            ]
        );
        // Distinct incidents are different problems even with the same job error.
        let mut a = failure(now, "x");
        a.components = serde_json::from_value(serde_json::json!([
            {"name":"pi","phase":"failed","before":null,"after":null,"changed":false,"error":"e","incident":"pi:build:a"}
        ])).unwrap();
        let mut b = a.clone();
        b.components[0].incident = Some("pi:build:b".into());
        assert_ne!(a.problem_signature(), b.problem_signature());
        assert!(
            record().problem_signature().is_none(),
            "successes have no signature"
        );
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
