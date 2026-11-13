use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const DAY: u64 = 86400;
pub fn revision() -> String {
    format!(
        "{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        std::process::id()
    )
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub home: PathBuf,
    pub workspace_roots: Vec<PathBuf>,
    #[serde(default)]
    pub observation_roots: Vec<PathBuf>,
    #[serde(default)]
    pub policy: Policy,
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.home.is_absolute() && self.home != Path::new("/"),
            "Invalid home"
        );
        ensure!(self.workspace_roots.len() <= 32, "Too many roots");
        ensure!(
            self.observation_roots.len() <= 16
                && self.observation_roots.iter().all(|p| p.is_absolute()),
            "Invalid observation roots"
        );
        for root in &self.workspace_roots {
            ensure!(
                root.starts_with(&self.home)
                    && root != &self.home
                    && root
                        .components()
                        .all(|c| !matches!(c, std::path::Component::ParentDir)),
                "Workspace must be beneath home"
            );
        }
        self.policy.validate()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub shutdown_enabled: bool,
    pub project_budget_gib: u64,
    pub shared_budget_gib: u64,
    pub warm_hours: u64,
    pub retention_days: u64,
    pub log_retention_days: u64,
    pub excluded_projects: Vec<PathBuf>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            shutdown_enabled: true,
            project_budget_gib: 64,
            shared_budget_gib: 8,
            warm_hours: 24,
            retention_days: 14,
            log_retention_days: 30,
            excluded_projects: vec![],
        }
    }
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=4096).contains(&self.project_budget_gib)
                && (1..=1024).contains(&self.shared_budget_gib),
            "Invalid cache budget"
        );
        ensure!(
            (1..=720).contains(&self.warm_hours)
                && (1..=365).contains(&self.retention_days)
                && (1..=365).contains(&self.log_retention_days),
            "Invalid retention"
        );
        ensure!(
            self.excluded_projects.len() <= 128
                && self.excluded_projects.iter().all(|p| p.is_absolute()
                    && !p
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))),
            "Invalid exclusions"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: String,
    pub scanned_at: u64,
    pub complete: bool,
    pub filesystem_total: u64,
    pub filesystem_available: u64,
    pub usage: Vec<Usage>,
    pub candidates: Vec<Candidate>,
    pub errors: Vec<String>,
    #[serde(default)]
    pub observation_notes: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Usage {
    pub path: PathBuf,
    pub category: String,
    pub bytes: u64,
    #[serde(default)]
    pub partial: bool,
    #[serde(default)]
    pub unreadable: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub path: PathBuf,
    pub project: PathBuf,
    pub kind: String,
    pub bytes: u64,
    pub newest: u64,
    pub fingerprint: u64,
    pub eligible: bool,
    pub protected: bool,
    #[serde(default)]
    pub activity_blocked: bool,
    pub reason: String,
}
pub(crate) fn project_kind(kind: &str) -> bool {
    matches!(kind, "cargo" | "cargo-aux" | "node-modules" | "logs")
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Run {
    pub started_at: u64,
    pub finished_at: u64,
    pub trigger: String,
    pub reclaimed: u64,
    pub removed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    pub details: Vec<String>,
    // The shutdown budget expired; distinct from an explicit cancellation.
    #[serde(default)]
    pub timed_out: bool,
    // A shutdown attempt that could not run. Nothing was deleted.
    #[serde(default)]
    pub error: String,
}
impl Run {
    // A shutdown that found nothing to do: only its time is worth keeping.
    pub(crate) fn idle_shutdown(&self) -> bool {
        self.trigger == "shutdown"
            && self.reclaimed == 0
            && self.removed == 0
            && self.skipped == 0
            && !self.cancelled
            && self.error.is_empty()
    }
}

// The measured candidates re-planned for a cleanup at `at`. Shutdown rechecks
// every lock and tool while removing, so scan-time activity does not hold a
// candidate back there; structural protection stays until a fresh scan.
pub fn replan(snapshot: &Snapshot, policy: &Policy, at: u64, shutdown: bool) -> Snapshot {
    let mut checked = Snapshot {
        candidates: snapshot.candidates.clone(),
        ..Default::default()
    };
    for c in &mut checked.candidates {
        if shutdown {
            c.activity_blocked = false;
            // Migrate snapshots written before temporary activity was separate
            // from structural/source protection. remove() rechecks every lock.
            if matches!(
                c.reason.as_str(),
                "Active build or unavailable Cargo lock" | "Active ecosystem tools"
            ) {
                c.protected = false;
            }
        }
        if c.eligible {
            c.reason.clear();
        }
    }
    plan(&mut checked, policy, at);
    checked
}

pub fn plan(snapshot: &mut Snapshot, policy: &Policy, at: u64) {
    let mut project: u64 = snapshot
        .candidates
        .iter()
        .filter(|c| project_kind(&c.kind))
        .map(|c| c.bytes)
        .sum();
    let mut shared: u64 = snapshot
        .candidates
        .iter()
        .filter(|c| !project_kind(&c.kind))
        .map(|c| c.bytes)
        .sum();
    snapshot
        .candidates
        .sort_by(|a, b| a.newest.cmp(&b.newest).then(a.path.cmp(&b.path)));
    for c in &mut snapshot.candidates {
        c.eligible = false;
        if c.protected || c.activity_blocked {
            continue;
        }
        c.reason.clear();
        if policy
            .excluded_projects
            .iter()
            .any(|p| c.path.starts_with(p))
        {
            c.reason = "Pinned project".into();
            continue;
        }
        if at.saturating_sub(c.newest) < policy.warm_hours * 3600 {
            c.reason = "Recently written; warm cache protection".into();
            continue;
        }
        let is_project = project_kind(&c.kind);
        let (remaining, budget) = if is_project {
            (&mut project, policy.project_budget_gib * GIB)
        } else {
            (&mut shared, policy.shared_budget_gib * GIB)
        };
        let days = if c.kind == "logs" {
            policy.log_retention_days
        } else {
            policy.retention_days
        };
        let expired = at.saturating_sub(c.newest) >= days * DAY;
        c.eligible = expired || (c.kind != "logs" && *remaining > budget);
        c.reason = if c.eligible {
            if expired {
                "Retention expired"
            } else {
                "Aggregate cache budget exceeded"
            }
        } else {
            "Within retention and budget"
        }
        .into();
        if c.eligible {
            *remaining = remaining.saturating_sub(c.bytes);
        }
    }
}
