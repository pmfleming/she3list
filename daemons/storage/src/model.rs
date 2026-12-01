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
pub fn now_ns() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    )
    .unwrap_or(u64::MAX)
}
// A file timestamp as nanoseconds since the epoch; pre-epoch times count as 0.
pub(crate) fn stamp_ns(seconds: i64, nanoseconds: i64) -> u64 {
    u64::try_from(seconds)
        .unwrap_or_default()
        .saturating_mul(1_000_000_000)
        .saturating_add(u64::try_from(nanoseconds).unwrap_or_default())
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
// Persisted policy tolerates fields it does not know (a newer version wrote
// it, then the system rolled back); D-Bus input does not (`from_request`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Policy {
    // Unattended deletion is an explicit opt-in. Absent (no policy saved, or a
    // policy without this field) means off; the daemon always writes it.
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
            shutdown_enabled: false,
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
    // A policy from a caller: only known fields, and valid values.
    pub fn from_request(params: serde_json::Value) -> Result<Self> {
        let known = serde_json::to_value(Self::default())?;
        if let (Some(given), Some(known)) = (params.as_object(), known.as_object())
            && let Some(field) = given.keys().find(|field| !known.contains_key(*field))
        {
            anyhow::bail!("unknown policy field `{field}`");
        }
        let policy: Self = serde_json::from_value(params)?;
        policy.validate()?;
        Ok(policy)
    }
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
    // Identifies the run across its checkpoint and history row, so recovery
    // never records a run twice.
    #[serde(default)]
    pub id: String,
    // Caches this run left partially deleted (stopped or changed mid-tree).
    #[serde(default)]
    pub partial: Vec<PathBuf>,
    // Caches an earlier run left partially deleted that this run finished.
    #[serde(default)]
    pub resumed: Vec<PathBuf>,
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
            && self.partial.is_empty()
            && self.resumed.is_empty()
            && self.details.is_empty()
    }
}
// A cache whose removal stopped mid-tree. The next cleanup finishes it before
// anything else, without age gating, while every other guard still applies.
// It is only valid for the same root directory, and only while nothing in the
// remaining tree was written after this daemon's last unlink (`at_ns`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Interrupted {
    pub path: PathBuf,
    pub project: PathBuf,
    pub kind: String,
    pub dev: u64,
    pub ino: u64,
    pub at_ns: u64,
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
