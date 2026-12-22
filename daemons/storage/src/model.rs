use crate::{
    advise::Advisory,
    units::{self, Membership, UnitScan},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const DAY: u64 = 86400;
fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}
pub fn revision() -> String {
    format!("{}-{}", since_epoch().as_nanos(), std::process::id())
}
pub fn now() -> u64 {
    since_epoch().as_secs()
}
pub(crate) fn now_ns() -> u64 {
    u64::try_from(since_epoch().as_nanos()).unwrap_or(u64::MAX)
}
pub(crate) fn now_ms() -> u128 {
    since_epoch().as_millis()
}
// A file timestamp in seconds since the epoch; pre-epoch times count as 0.
pub(crate) fn stamp(seconds: i64) -> u64 {
    u64::try_from(seconds).unwrap_or_default()
}
// A file timestamp as nanoseconds since the epoch; pre-epoch times count as 0.
pub(crate) fn stamp_ns(seconds: i64, nanoseconds: i64) -> u64 {
    stamp(seconds)
        .saturating_mul(1_000_000_000)
        .saturating_add(stamp(nanoseconds))
}
pub(crate) fn has_parent_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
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
    // Where agent sessions keep their temporary files. Built in: when the
    // configuration does not name it, `/tmp/claude-<uid>` of the daemon's
    // own user; null turns it off. Only another `claude-<uid>` directory is
    // accepted, so that tests can measure a fixture instead.
    #[serde(default = "agent_scratch_root")]
    pub agent_scratch: Option<PathBuf>,
    // Where state is kept. Absent: `<home>/.local/state/storage-daemon`, the
    // only directory the units may write. Another one lets an inventory of
    // the real roots run beside the installed daemon without touching its
    // state.
    #[serde(default)]
    pub state_directory: Option<PathBuf>,
}
fn agent_scratch_root() -> Option<PathBuf> {
    Some(PathBuf::from("/tmp").join(agent_scratch_name()))
}
fn agent_scratch_name() -> String {
    format!("claude-{}", crate::caches::uid())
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
        ensure!(
            self.workspace_roots
                .iter()
                .all(|root| root.starts_with(&self.home)
                    && root != &self.home
                    && !has_parent_dir(root)),
            "Workspace must be beneath home"
        );
        ensure!(
            self.agent_scratch.as_deref().is_none_or(|root| {
                root.is_absolute()
                    && !has_parent_dir(root)
                    && root.file_name() == Some(agent_scratch_name().as_ref())
            }),
            "Invalid agent scratch root"
        );
        ensure!(
            self.state_directory
                .as_deref()
                .is_none_or(|path| path.is_absolute() && !has_parent_dir(path)),
            "Invalid state directory"
        );
        self.policy.validate()
    }
    // Strictly inside a configured workspace root.
    pub(crate) fn in_workspace(&self, path: &Path) -> bool {
        self.workspace_roots
            .iter()
            .any(|root| path.starts_with(root) && path != root)
    }
}
// Persisted policy tolerates fields it does not know (a newer version wrote
// it, then the system rolled back); D-Bus input does not (`from_request`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Policy {
    // Each kind of unattended deletion is its own explicit opt-in, taken only
    // from the owner's saved policy. Absent (no policy saved, or a policy
    // without the field) means off; the daemon always writes every field.
    pub shutdown_enabled: bool,
    // Cleanup while the machine runs: under pressure and as housekeeping.
    pub auto_enabled: bool,
    pub project_budget_gib: u64,
    pub shared_budget_gib: u64,
    // Available space below the floor is pressure; pressure cleanup stops
    // once available space reaches the target.
    pub min_free_gib: u64,
    pub target_free_gib: u64,
    pub warm_hours: u64,
    pub retention_days: u64,
    pub log_retention_days: u64,
    pub excluded_projects: Vec<PathBuf>,
    // Removing cold units from inside Cargo profiles that are still in use,
    // on every trigger: its own opt-in, off like the unattended ones.
    pub units_enabled: bool,
    // A unit is cold once unused for this long. Atime is recorded about once
    // a day (relatime), so two days is the shortest span that can be proven.
    pub unit_retention_days: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            shutdown_enabled: false,
            auto_enabled: false,
            project_budget_gib: 64,
            shared_budget_gib: 8,
            min_free_gib: 100,
            target_free_gib: 150,
            warm_hours: 24,
            retention_days: 14,
            log_retention_days: 30,
            excluded_projects: vec![],
            units_enabled: false,
            unit_retention_days: 7,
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
            (1..=65536).contains(&self.min_free_gib)
                && (self.min_free_gib..=65536).contains(&self.target_free_gib),
            "Invalid free space floor or target"
        );
        ensure!(
            (1..=720).contains(&self.warm_hours)
                && (1..=365).contains(&self.retention_days)
                && (1..=365).contains(&self.log_retention_days)
                && (2..=365).contains(&self.unit_retention_days),
            "Invalid retention"
        );
        ensure!(
            self.excluded_projects.len() <= 128
                && self
                    .excluded_projects
                    .iter()
                    .all(|p| p.is_absolute() && !has_parent_dir(p)),
            "Invalid exclusions"
        );
        Ok(())
    }
    // The same limits with every opt-in deletion off.
    pub(crate) fn attended_only(&self) -> Self {
        Self {
            shutdown_enabled: false,
            auto_enabled: false,
            units_enabled: false,
            ..self.clone()
        }
    }
    // Pinned by the owner: never selected, never resumed.
    pub(crate) fn pins(&self, path: &Path) -> bool {
        self.excluded_projects.iter().any(|p| path.starts_with(p))
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: String,
    pub scanned_at: u64,
    pub complete: bool,
    pub filesystem_total: u64,
    pub filesystem_available: u64,
    // What the filesystem holding home counted as allocated when the scan
    // started (blocks − bfree); absent from snapshots of older versions.
    #[serde(default)]
    pub filesystem_used: u64,
    // How the observation roots' rows were measured.
    #[serde(default)]
    pub observed: Option<Observed>,
    pub usage: Vec<Usage>,
    pub candidates: Vec<Candidate>,
    pub errors: Vec<String>,
    #[serde(default)]
    pub observation_notes: Vec<String>,
    // What cold units inside Cargo profiles were measured against; absent
    // from snapshots of older versions.
    #[serde(default)]
    pub unit_scan: Option<UnitScan>,
    // Read-only advice measured by this scan; `storage.getState` shows it
    // beside the snapshot rather than in it.
    #[serde(default)]
    pub advisories: Vec<Advisory>,
    // Which units each band holds: saved privately beside the snapshot by
    // the scan that measured them, never returned with it.
    #[serde(skip)]
    pub membership: Option<Membership>,
}
// When and how observation roots were measured, and which: thoroughly by the
// scheduled inventory, or quickly by an inventory someone waits for. A
// thorough observation is carried forward, unchanged, by the quick
// inventories that reuse its rows.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Observed {
    pub measured_at: u64,
    pub thorough: bool,
    pub roots: Vec<PathBuf>,
}
// The filesystem holding home, read when asked. `used` is what the filesystem
// counts as allocated (blocks − bfree, reserved blocks included); `available`
// is what an unprivileged user can still write.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Space {
    pub total: u64,
    pub used: u64,
    pub available: u64,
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
    // When the row's bytes were measured: the scan's own time, or the time of
    // the thorough inventory an observation row was reused from (0 in
    // snapshots of older versions).
    #[serde(default)]
    pub measured_at: u64,
    // The row of the filesystem holding home that no inventory measured:
    // its used bytes less every byte measured on it. Never a tree of its own.
    #[serde(default)]
    pub remainder: bool,
}
// The remainder row's category.
pub const NOT_MEASURED: &str = "not measured";
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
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
    // A band's number of cold units; absent on every other candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<usize>,
}
// One agent session's temporary files, `<root>/<project slug>/<session id>`.
// Shown with size and last use, never selected by any plan, trigger, budget
// or free space: removed only when a manual request names it.
pub const AGENT_SCRATCH: &str = "agent-scratch";
// The reasons an agent session carries: in use, or waiting for the owner.
pub const SESSION_IN_USE: &str = "In use by an agent session";
pub const ON_REQUEST: &str = "Removed only on request";
// Kinds no plan ever selects.
pub(crate) fn on_request(kind: &str) -> bool {
    kind == AGENT_SCRATCH
}
pub(crate) fn project_kind(kind: &str) -> bool {
    matches!(kind, "cargo" | "cargo-aux" | "node-modules" | "logs")
}
// Build outputs and log batches never hold source manifests.
pub(crate) fn manifests_refused(kind: &str) -> bool {
    matches!(kind, "cargo" | "cargo-shared" | "cargo-aux" | "logs")
}
// Dependency and browser downloads, and agent scratch, may contain symlinks,
// never followed.
pub(crate) fn links_allowed(kind: &str) -> bool {
    matches!(kind, "node" | "node-modules" | "playwright" | AGENT_SCRATCH)
}
// A pressure run that found nothing it could remove; pressure then waits.
pub const NOTHING_LEFT: &str = "Nothing left to clean";
const MAX_DETAILS: usize = 64;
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
    // Notes left out of `details`, counted while the run is under way.
    #[serde(skip)]
    pub dropped: usize,
}
impl Run {
    // An unattended run that found nothing to do: only its time is worth
    // keeping. A pressure run says so in its one note.
    pub(crate) fn idle(&self) -> bool {
        self.trigger != Trigger::Manual.name()
            && self.reclaimed == 0
            && self.removed == 0
            && self.skipped == 0
            && !self.cancelled
            && self.error.is_empty()
            && self.partial.is_empty()
            && self.resumed.is_empty()
            && (self.details.is_empty() || self.details == [NOTHING_LEFT])
    }
    // Bounded details: the first notes explain a run best. Past the limit the
    // last line says how many more there were, so no skip goes unmentioned.
    pub(crate) fn note(&mut self, message: String) {
        if self.details.len() < MAX_DETAILS {
            self.details.push(message);
            return;
        }
        // The note the last line held is one of them.
        self.dropped = self.dropped.max(1) + 1;
        self.details[MAX_DETAILS - 1] = format!("{} more notes not shown", self.dropped);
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
impl Interrupted {
    pub(crate) fn new(candidate: &Candidate, (dev, ino): (u64, u64)) -> Self {
        Self {
            path: candidate.path.clone(),
            project: candidate.project.clone(),
            kind: candidate.kind.clone(),
            dev,
            ino,
            at_ns: now_ns(),
        }
    }
    pub(crate) fn candidate(&self) -> Candidate {
        Candidate {
            path: self.path.clone(),
            project: self.project.clone(),
            kind: self.kind.clone(),
            eligible: true,
            ..Default::default()
        }
    }
}

// What started a cleanup. History rows carry its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    // The owner reviewed a preview and asked for it.
    Manual,
    // After user sessions stop.
    Shutdown,
    // Available space fell below the floor while running.
    Pressure,
    // The periodic run while space is fine.
    Housekeeping,
}
impl Trigger {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Shutdown => "shutdown",
            Self::Pressure => "pressure",
            Self::Housekeeping => "housekeeping",
        }
    }
    // Nobody reviewed what it removes: it plans from the measured candidates
    // itself, never from a manual selection, and rechecks activity at removal.
    pub fn unattended(self) -> bool {
        self != Self::Manual
    }
    // How long it may spend removing. Shutdown must fit the unit's stop
    // limit; runs while the machine is up stay well inside their unit's.
    pub fn seconds(self) -> u64 {
        match self {
            Self::Manual => 300,
            Self::Shutdown => 45,
            Self::Pressure | Self::Housekeeping => 600,
        }
    }
    // Whether the owner's policy lets it delete anything.
    pub fn permitted(self, policy: &Policy) -> bool {
        match self {
            Self::Manual => true,
            Self::Shutdown => policy.shutdown_enabled,
            Self::Pressure | Self::Housekeeping => policy.auto_enabled,
        }
    }
}

// The measured candidates re-planned for a cleanup at `at`. Unattended
// cleanup rechecks every lock and tool while removing, so scan-time activity
// does not hold a candidate back there; structural protection stays until a
// fresh scan. `available` is the live free space the plan starts from.
pub fn replan(
    snapshot: &Snapshot,
    policy: &Policy,
    at: u64,
    trigger: Trigger,
    available: u64,
) -> Snapshot {
    let mut checked = Snapshot {
        candidates: snapshot.candidates.clone(),
        unit_scan: snapshot.unit_scan.clone(),
        ..Default::default()
    };
    for c in &mut checked.candidates {
        if trigger.unattended() {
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
    plan(&mut checked, policy, at, trigger, available);
    checked
}

const RETENTION_EXPIRED: &str = "Retention expired";
// The aggregate budget a kind counts against: 0 shared, 1 project. Completed
// log batches age out by their own retention, agent sessions wait for the
// owner, and a band's bytes are already its profile's; they count against
// neither.
fn budget(kind: &str) -> Option<usize> {
    (kind != "logs" && !on_request(kind) && !units::band(kind))
        .then(|| usize::from(project_kind(kind)))
}
// Select by age and budgets, then, under pressure, by free space. `available`
// is the live free space: a plan never reads it from a snapshot. Bands of
// cold units are decided first; the bytes a selected band frees no longer
// count as its profile's, and a profile selected whole supersedes its bands.
pub fn plan(snapshot: &mut Snapshot, policy: &Policy, at: u64, trigger: Trigger, available: u64) {
    snapshot
        .candidates
        .sort_by(|a, b| a.newest.cmp(&b.newest).then(a.path.cmp(&b.path)));
    let freed = units::plan(snapshot, policy, at);
    let size = |c: &Candidate| {
        c.bytes
            .saturating_sub(freed.get(&c.path).copied().unwrap_or(0))
    };
    let mut remaining = budgets(&snapshot.candidates, policy, &size);
    for c in &mut snapshot.candidates {
        select(c, policy, at, &mut remaining, &size);
    }
    units::supersede(snapshot);
    if under_pressure(policy, trigger, available) {
        relieve(snapshot, policy, at, available, &size);
        units::supersede(snapshot);
    }
}
// Remaining bytes per budget, over what this daemon may manage. A pinned
// candidate is the owner's to keep and a protected one cannot be removed
// until a fresh scan, so neither may push another over a budget. One in
// use counts: it is managed, only held back for now.
fn budgets(
    candidates: &[Candidate],
    policy: &Policy,
    size: &dyn Fn(&Candidate) -> u64,
) -> [u64; 2] {
    let mut remaining = [0u64; 2];
    for c in candidates {
        if let Some(budget) = budget(&c.kind)
            && managed(c, policy)
        {
            remaining[budget] = remaining[budget].saturating_add(size(c));
        }
    }
    remaining
}
// One candidate's place in the plan by age and budgets. A band was decided
// before; what is selected no longer counts against its budget.
fn select(
    c: &mut Candidate,
    policy: &Policy,
    at: u64,
    remaining: &mut [u64; 2],
    size: &dyn Fn(&Candidate) -> u64,
) {
    if units::band(&c.kind) {
        return;
    }
    c.eligible = false;
    if c.protected || c.activity_blocked {
        return;
    }
    if on_request(&c.kind) {
        c.reason = ON_REQUEST.into();
        return;
    }
    let left = budget(&c.kind).map_or(0, |budget| remaining[budget]);
    let (eligible, reason) = decide(c, policy, at, left);
    c.eligible = eligible;
    c.reason = reason.into();
    if eligible && let Some(budget) = budget(&c.kind) {
        remaining[budget] = remaining[budget].saturating_sub(size(c));
    }
}
// Whether a candidate's bytes count towards its budget.
fn managed(c: &Candidate, policy: &Policy) -> bool {
    !c.protected && !policy.pins(&c.path)
}
// A pressure run always works towards the target. The manual preview does
// only while space is below the floor; the other triggers never do.
fn under_pressure(policy: &Policy, trigger: Trigger, available: u64) -> bool {
    match trigger {
        Trigger::Pressure => true,
        Trigger::Manual => available < policy.min_free_gib.saturating_mul(GIB),
        Trigger::Shutdown | Trigger::Housekeeping => false,
    }
}
pub const DISK_SPACE_LOW: &str = "Disk space low";
// After age and budgets, select further cold candidates, oldest last use
// first, until the space already selected and the space available reach the
// target. Pins, protection, activity and the warm window still hold, log
// batches keep their own retention and bands their unit retention. A profile
// adds only what its selected bands do not already free. Removal rechecks the
// actual free space.
fn relieve(
    snapshot: &mut Snapshot,
    policy: &Policy,
    at: u64,
    available: u64,
    size: &dyn Fn(&Candidate) -> u64,
) {
    let target = policy.target_free_gib.saturating_mul(GIB);
    let selected = snapshot.candidates.iter().filter(|c| c.eligible);
    let mut projected = selected.fold(available, |sum, c| sum.saturating_add(c.bytes));
    for c in &mut snapshot.candidates {
        if projected >= target {
            break;
        }
        if c.eligible || !spare(c, policy, at) {
            continue;
        }
        c.eligible = true;
        c.reason = DISK_SPACE_LOW.into();
        projected = projected.saturating_add(size(c));
    }
}
// Whether free space may select a candidate at `at`: cold, unpinned,
// unprotected, not in use, and neither a log batch, a band nor a kind removed
// only on request. A pressure run goes on to these, oldest first, when what
// it selected falls short at removal.
pub(crate) fn spare(c: &Candidate, policy: &Policy, at: u64) -> bool {
    let warm = at.saturating_sub(c.newest) < policy.warm_hours * 3600;
    !(c.protected
        || c.activity_blocked
        || c.kind == "logs"
        || on_request(&c.kind)
        || units::band(&c.kind)
        || warm
        || policy.pins(&c.path))
}
// Whether an unprotected candidate is selected at `at`, and why.
fn decide(c: &Candidate, policy: &Policy, at: u64, remaining: u64) -> (bool, &'static str) {
    let age = at.saturating_sub(c.newest);
    if policy.pins(&c.path) {
        return (false, "Pinned project");
    }
    if age < policy.warm_hours * 3600 {
        return (false, "Recently written; warm cache protection");
    }
    let logs = c.kind == "logs";
    let (days, budget) = match (logs, project_kind(&c.kind)) {
        (true, _) => (policy.log_retention_days, 0),
        (false, true) => (policy.retention_days, policy.project_budget_gib * GIB),
        (false, false) => (policy.retention_days, policy.shared_budget_gib * GIB),
    };
    if age >= days * DAY {
        (true, RETENTION_EXPIRED)
    } else if !logs && remaining > budget {
        (true, "Aggregate cache budget exceeded")
    } else {
        (false, "Within retention and budget")
    }
}
// Whether a selected candidate's last use, measured again at removal, no
// longer supports its selection: inside the warm window, or inside retention
// when retention was the reason. A budget selection needs only the former.
pub(crate) fn used_since(c: &Candidate, policy: &Policy, at: u64, newest: u64) -> bool {
    let age = at.saturating_sub(newest);
    let days = if c.kind == "logs" {
        policy.log_retention_days
    } else {
        policy.retention_days
    };
    age < policy.warm_hours * 3600 || (c.reason == RETENTION_EXPIRED && age < days * DAY)
}

#[cfg(test)]
mod tests {
    use super::{
        Candidate, DAY, DISK_SPACE_LOW, GIB, Policy, Snapshot, Trigger, plan, replan, used_since,
    };
    fn candidate(name: &str, kind: &str, gib: u64, age_days: u64, at: u64) -> Candidate {
        Candidate {
            path: format!("/home/u/Projects/{name}").into(),
            project: format!("/home/u/Projects/{name}").into(),
            kind: kind.into(),
            bytes: gib * GIB,
            newest: at - age_days * DAY,
            ..Default::default()
        }
    }
    fn selected(snapshot: &Snapshot) -> Vec<&str> {
        let eligible = snapshot.candidates.iter().filter(|c| c.eligible);
        eligible
            .map(|c| c.path.file_name().unwrap().to_str().unwrap())
            .collect()
    }
    #[test]
    fn completed_logs_count_against_no_budget() {
        let at = 100 * DAY;
        let policy = Policy {
            project_budget_gib: 10,
            ..Default::default()
        };
        // Within the project budget on their own; a large log batch beside
        // them used to push them over it.
        let mut snapshot = Snapshot {
            candidates: vec![
                candidate("logs", "logs", 40, 3, at),
                candidate("old", "cargo", 6, 5, at),
                candidate("new", "cargo", 3, 2, at),
            ],
            ..Default::default()
        };
        plan(&mut snapshot, &policy, at, Trigger::Manual, u64::MAX);
        assert!(selected(&snapshot).is_empty(), "{snapshot:?}");
        // Over budget without them, the oldest goes first as before.
        snapshot
            .candidates
            .push(candidate("more", "node-modules", 2, 4, at));
        plan(&mut snapshot, &policy, at, Trigger::Manual, u64::MAX);
        assert_eq!(selected(&snapshot), ["old"]);
    }
    #[test]
    fn pinned_and_protected_bytes_do_not_count_against_budgets() {
        let at = 100 * DAY;
        // The owner's scratchpad alone is far over the 64 GiB project budget.
        let policy = Policy {
            excluded_projects: vec!["/home/u/Projects/scratchpad".into()],
            ..Default::default()
        };
        let mut held = candidate("held", "cargo", 200, 6, at);
        held.protected = true;
        let mut snapshot = Snapshot {
            candidates: vec![
                candidate("scratchpad", "cargo", 337, 5, at),
                held,
                candidate("a", "cargo", 20, 5, at),
                candidate("b", "node-modules", 10, 3, at),
            ],
            ..Default::default()
        };
        // 30 GiB the daemon may manage: inside the budget, nothing selected.
        for trigger in [Trigger::Manual, Trigger::Housekeeping, Trigger::Shutdown] {
            let planned = replan(&snapshot, &policy, at, trigger, u64::MAX);
            assert!(selected(&planned).is_empty(), "{trigger:?}: {planned:?}");
        }
        // A cache in use counts: it is managed, only held back for now.
        let mut busy = candidate("busy", "cargo", 40, 2, at);
        busy.activity_blocked = true;
        snapshot.candidates.push(busy);
        plan(&mut snapshot, &policy, at, Trigger::Manual, u64::MAX);
        assert_eq!(selected(&snapshot), ["a"]);
    }
    // Cold, warm, pinned, protected, in use and log candidates; budgets far
    // above them, so only retention and free space select anything.
    fn pressured(at: u64) -> (Policy, Snapshot) {
        let policy = Policy {
            project_budget_gib: 4096,
            shared_budget_gib: 1024,
            excluded_projects: vec!["/home/u/Projects/pinned".into()],
            ..Default::default()
        };
        let mut candidates = vec![
            candidate("expired", "cargo", 30, 20, at),
            candidate("cold", "node-modules", 30, 10, at),
            candidate("cooler", "cargo", 30, 12, at),
            candidate("recent", "cargo", 30, 3, at),
            candidate("warm", "cargo", 40, 0, at),
            candidate("logs", "logs", 50, 25, at),
            candidate("pinned", "cargo", 30, 13, at),
            candidate("protected", "cargo", 30, 13, at),
            candidate("in-use", "cargo", 30, 13, at),
        ];
        candidates[7].protected = true;
        candidates[8].activity_blocked = true;
        let snapshot = Snapshot {
            candidates,
            ..Default::default()
        };
        (policy, snapshot)
    }
    #[test]
    fn free_space_selects_cold_caches_oldest_first_until_the_target() {
        let at = 100 * DAY;
        let (policy, measured) = pressured(at);
        let planned = |trigger: Trigger, available_gib: u64| {
            let mut snapshot = measured.clone();
            plan(&mut snapshot, &policy, at, trigger, available_gib * GIB);
            snapshot
        };
        let reason = |snapshot: &Snapshot, name: &str| {
            let found = snapshot.candidates.iter().find(|c| c.path.ends_with(name));
            found.unwrap().reason.clone()
        };
        // Above the floor the preview selects by age alone.
        assert_eq!(selected(&planned(Trigger::Manual, 120)), ["expired"]);
        // Below it: oldest last use first until 90 + 30 + 30 reaches 150.
        let low = planned(Trigger::Manual, 90);
        assert_eq!(selected(&low), ["expired", "cooler"]);
        assert_eq!(reason(&low, "cooler"), DISK_SPACE_LOW);
        // Nearly full: every cold, unpinned, unprotected, idle non-log cache,
        // and still never a warm one.
        let full = planned(Trigger::Manual, 5);
        assert_eq!(selected(&full), ["expired", "cooler", "cold", "recent"]);
        // Shutdown and housekeeping never select by space.
        for trigger in [Trigger::Shutdown, Trigger::Housekeeping] {
            assert_eq!(selected(&planned(trigger, 5)), ["expired"], "{trigger:?}");
        }
        // A pressure run works towards the target even above the floor.
        assert_eq!(selected(&planned(Trigger::Pressure, 120)), ["expired"]);
        let pressure = planned(Trigger::Pressure, 110);
        assert_eq!(selected(&pressure), ["expired", "cooler"]);
        // It rechecks activity at removal, so scan-time use does not hold a
        // candidate back; structural protection and pins still do.
        let replanned = replan(&measured, &policy, at, Trigger::Pressure, 5 * GIB);
        let mut chosen = selected(&replanned);
        chosen.sort();
        assert_eq!(chosen, ["cold", "cooler", "expired", "in-use", "recent"]);
    }
    #[test]
    fn agent_sessions_are_never_selected_and_never_change_what_is() {
        use super::{AGENT_SCRATCH, ON_REQUEST};
        let at = 100 * DAY;
        let (mut policy, without) = pressured(at);
        policy.project_budget_gib = 64;
        policy.shared_budget_gib = 8;
        // Old and huge: any other kind would be selected by age, budget and
        // space alike.
        let mut with = without.clone();
        for (name, gib) in [("session-a", 500), ("session-b", 2)] {
            with.candidates
                .push(candidate(name, AGENT_SCRATCH, gib, 60, at));
        }
        for trigger in [
            Trigger::Manual,
            Trigger::Shutdown,
            Trigger::Pressure,
            Trigger::Housekeeping,
        ] {
            for available_gib in [5, 120, 1000] {
                let decide = |snapshot: &Snapshot| {
                    let mut chosen = replan(snapshot, &policy, at, trigger, available_gib * GIB);
                    chosen.candidates.retain(|c| c.kind != AGENT_SCRATCH);
                    let mut chosen: Vec<_> =
                        selected(&chosen).into_iter().map(String::from).collect();
                    chosen.sort();
                    chosen
                };
                let case = format!("{trigger:?} at {available_gib} GiB");
                assert_eq!(decide(&with), decide(&without), "{case}");
                let planned = replan(&with, &policy, at, trigger, available_gib * GIB);
                for session in planned
                    .candidates
                    .iter()
                    .filter(|c| c.kind == AGENT_SCRATCH)
                {
                    assert!(!session.eligible, "{case}");
                    assert_eq!(session.reason, ON_REQUEST, "{case}");
                }
            }
        }
    }
    #[test]
    fn a_run_past_its_note_limit_says_how_many_more_it_left_out() {
        use super::Run;
        let noted = |count: usize| {
            let mut run = Run::default();
            for i in 0..count {
                run.note(format!("note {i}"));
            }
            run.details
        };
        let all = noted(64);
        assert_eq!((all.len(), all[63].as_str()), (64, "note 63"));
        let more = noted(70);
        assert_eq!(more.len(), 64);
        assert_eq!(more[62], "note 62");
        assert_eq!(more[63], "7 more notes not shown");
        assert_eq!(noted(65)[63], "2 more notes not shown");
    }
    #[test]
    fn a_cache_chosen_for_space_is_refused_at_removal_only_when_warm_again() {
        let at = 100 * DAY;
        let policy = Policy::default();
        let mut chosen = candidate("cold", "cargo", 30, 3, at);
        chosen.reason = DISK_SPACE_LOW.into();
        // Inside retention is no reason to keep it; inside the warm window is.
        assert!(!used_since(&chosen, &policy, at, at - 2 * DAY));
        assert!(used_since(&chosen, &policy, at, at - 3600));
    }
}
