// What the daemon reckons with. The types that it also answers with are those of the api.
use crate::{
    caches::RQLENS_HELPERS,
    units::{self, Membership, UnitScan},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::{Never, Refused};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub use storage_api::model::{
    Advisory, Candidate, Category, Held, Inventory, Kind, Observed, Policy, Reason, Run, Space,
    Trigger, Usage,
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

pub(crate) fn now_ms() -> u128 {
    since_epoch().as_millis()
}
// A file timestamp in seconds since the epoch; pre-epoch times count as 0.
pub(crate) fn stamp(seconds: i64) -> u64 {
    u64::try_from(seconds).unwrap_or_default()
}

pub(crate) fn has_parent_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

// Written by Nix, as JSON.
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
    // Where state is kept. Absent: `<home>/.local/state/she3list-storage`.
    // Another one lets a second daemon measure the real roots beside the
    // installed one without touching its state.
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
        self.apart()?;
        valid(&self.policy)
    }
    // A place has one rule. What only a person may remove is in no place where the daemon
    // decides, nor the other way round, and the state is in none of them: neither as the
    // paths are written, nor where they lead to now.
    fn apart(&self) -> Result<()> {
        let state = crate::state::directory(self);
        let caches = crate::caches::SHARED_CACHES.map(|(suffix, _)| suffix);
        let caches = caches.into_iter().chain([".cargo", RQLENS_HELPERS]);
        let cleaned: Vec<_> = (self.workspace_roots.iter().cloned())
            .chain(caches.map(|suffix| self.home.join(suffix)))
            .collect();
        let scratch = self.agent_scratch.iter();
        let pairs = (scratch.clone().chain([&state]))
            .flat_map(|one| cleaned.iter().map(move |other| (one, other)))
            .chain(scratch.map(|root| (root, &state)));
        let within = |a: &Path, b: &Path| a.starts_with(b) || b.starts_with(a);
        for (one, other) in pairs {
            let led = |path: &Path| resolved(path).unwrap_or_else(|_| path.into());
            ensure!(
                !within(one, other) && !within(&led(one), &led(other)),
                "{} and {} overlap: one of them has other rules for what may go",
                one.display(),
                other.display()
            );
        }
        Ok(())
    }
    // Strictly inside a configured workspace root.
    pub(crate) fn in_workspace(&self, path: &Path) -> bool {
        self.workspace_roots
            .iter()
            .any(|root| path.starts_with(root) && path != root)
    }
}
// Where a path leads to: what there is of it without symlinks, and then the rest.
pub(crate) fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    for existing in path.ancestors() {
        match std::fs::canonicalize(existing) {
            Ok(real) => {
                let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
                let whole = real.join(rest);
                return Ok(whole.components().as_path().into());
            }
            // A link that leads nowhere is not a place that does not exist yet.
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && std::fs::symlink_metadata(existing).is_err() => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::NotFound.into())
}
// What the owner keeps, found where it is now: a pin may be a link, or a place that is
// mounted somewhere else too.
pub(crate) struct Pins {
    paths: Vec<PathBuf>,
    // The pinned places, and everything that they are in.
    pinned: HashSet<(u64, u64)>,
    around: HashSet<(u64, u64)>,
    // What was found where, for who asks about many paths at one moment.
    found: Option<RefCell<Found>>,
}
type Found = HashMap<PathBuf, Option<(u64, u64)>>;
// This is the only way in which anything here asks whether something is pinned.
impl Pins {
    // For one plan: every place is looked at once.
    pub(crate) fn at_once(policy: &Policy) -> Self {
        Self {
            found: Some(RefCell::default()),
            ..Self::of(policy)
        }
    }
    // For a cleanup: every place is looked at every time.
    pub(crate) fn of(policy: &Policy) -> Self {
        let mut paths = policy.excluded_projects.clone();
        paths.extend(
            (policy.excluded_projects.iter()).filter_map(|path| std::fs::canonicalize(path).ok()),
        );
        let places = |paths: &mut dyn Iterator<Item = &Path>| paths.filter_map(place).collect();
        Self {
            pinned: places(&mut paths.iter().map(PathBuf::as_path)),
            around: places(&mut paths.iter().flat_map(|path| path.ancestors())),
            paths,
            found: None,
        }
    }
    // Whether the owner keeps this path, a folder that it is in, or something in it:
    // removing it would take what is kept.
    pub(crate) fn hold(&self, path: &Path) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        let place = |path: &Path| match &self.found {
            Some(found) => *(found.borrow_mut().entry(path.into())).or_insert_with(|| place(path)),
            None => place(path),
        };
        (self.paths.iter()).any(|kept| path.starts_with(kept) || kept.starts_with(path))
            || place(path).is_some_and(|it| self.around.contains(&it))
            || (path.ancestors().filter_map(place)).any(|it| self.pinned.contains(&it))
    }
}
fn place(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}
// A policy from a file holds to the limits a caller's has to hold to.
pub(crate) fn valid(policy: &Policy) -> Result<()> {
    match policy.check::<Never>() {
        Err(Refused::Invalid { field, rule }) => {
            anyhow::bail!("Invalid policy: `{}` breaks {rule:?}", field.as_str())
        }
        _ => Ok(()),
    }
}
// The same limits with every opt-in deletion off.
pub(crate) fn attended_only(policy: &Policy) -> Policy {
    Policy {
        shutdown_enabled: false,
        auto_enabled: false,
        units_enabled: false,
        ..policy.clone()
    }
}
// What a scan measured and a plan decided, as it is kept in a file. Callers get
// most of it as an `Inventory`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: String,
    // What it was planned under last. A person's cleanup takes no other plan.
    pub policy: Policy,
    // The number of that policy. The same policy has another one when it is saved again.
    pub policy_generation: u64,
    pub scanned_at: u64,
    pub complete: bool,
    // The filesystem holding home, when the scan started.
    pub filesystem: Space,
    // How the observation roots' rows were measured.
    pub observed: Option<Observed>,
    pub usage: Vec<Usage>,
    pub candidates: Vec<Candidate>,
    pub errors: Vec<String>,
    pub observation_notes: Vec<String>,
    // What cold units inside Cargo profiles were measured against.
    pub unit_scan: Option<UnitScan>,
    // Read-only advice measured by this scan; `storage.state` has it.
    pub advisories: Vec<Advisory>,
    // Which units each band holds: saved beside the snapshot by the scan that
    // measured them, never in it.
    #[serde(skip)]
    pub membership: Option<Membership>,
}
impl Snapshot {
    // What callers see of it.
    pub fn inventory(&self) -> Inventory {
        Inventory {
            revision: self.revision.clone(),
            scanned_at: self.scanned_at,
            complete: self.complete,
            filesystem: self.filesystem,
            observed: self.observed.clone(),
            usage: self.usage.clone(),
            candidates: self.candidates.clone(),
            errors: self.errors.clone(),
            observation_notes: self.observation_notes.clone(),
        }
    }
}
// Kinds no plan ever selects. One agent session's temporary files are shown with
// size and last use, and removed only when a manual request names them.
pub(crate) fn on_request(kind: Kind) -> bool {
    kind == Kind::AgentScratch
}
pub(crate) fn project_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Cargo | Kind::CargoAux | Kind::NodeModules | Kind::Logs
    )
}
// Build outputs and log batches never hold source manifests.
pub(crate) fn manifests_refused(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Cargo | Kind::CargoShared | Kind::CargoAux | Kind::Logs
    )
}
// Dependency and browser downloads, and agent scratch, may contain symlinks,
// never followed.
pub(crate) fn links_allowed(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Node | Kind::NodeModules | Kind::Playwright | Kind::AgentScratch
    )
}
// A pressure run that found nothing it could remove; pressure then waits.
pub const NOTHING_LEFT: &str = "Nothing left to clean";
const MAX_DETAILS: usize = 64;
// What a run says about itself besides its numbers.
pub(crate) trait Report {
    // An unattended run that found nothing to do: only its time is worth
    // keeping. A pressure run says so in its one note.
    fn idle(&self) -> bool;
    // Bounded details: the first notes explain a run best, and the rest are
    // counted, so no skip goes unmentioned.
    fn note(&mut self, message: String);
    // What has to be said, in the place of the last note if there is no other.
    fn insist(&mut self, message: String);
}
impl Report for Run {
    fn idle(&self) -> bool {
        self.trigger != Trigger::Manual
            && self.reclaimed == 0
            && self.removed == 0
            && self.skipped == 0
            && !self.cancelled
            && self.error.is_none()
            && self.partial.is_empty()
            && (self.details.is_empty() || self.details == [NOTHING_LEFT])
    }
    fn note(&mut self, message: String) {
        if self.details.len() < MAX_DETAILS {
            self.details.push(message);
        } else {
            self.details_left_out += 1;
        }
    }
    fn insist(&mut self, message: String) {
        if self.details.len() >= MAX_DETAILS {
            self.details_left_out += self.details.len() + 1 - MAX_DETAILS;
            self.details.truncate(MAX_DETAILS - 1);
        }
        self.details.push(message);
    }
}
// How long a cleanup may spend removing. At shutdown it must fit the unit's stop
// limit.
pub(crate) fn seconds(trigger: Trigger) -> u64 {
    match trigger {
        Trigger::Manual => 300,
        Trigger::Shutdown => 45,
        Trigger::Pressure | Trigger::Housekeeping => 600,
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
    if trigger.unattended() {
        for c in &mut checked.candidates {
            c.activity_blocked = false;
        }
    }
    plan(&mut checked, policy, at, trigger, available);
    checked
}

// The aggregate budget a kind counts against: 0 shared, 1 project. Completed
// log batches age out by their own retention, agent sessions wait for the
// owner, and a band's bytes are already its profile's; they count against
// neither.
fn budget(kind: Kind) -> Option<usize> {
    (kind != Kind::Logs && !on_request(kind) && !units::band(kind))
        .then(|| usize::from(project_kind(kind)))
}
// Select by age and budgets, then, under pressure, by free space. `available`
// is the live free space: a plan never reads it from a snapshot. Bands of
// cold units are decided first; the bytes a selected band frees no longer
// count as its profile's, and a profile selected whole supersedes its bands.
pub fn plan(snapshot: &mut Snapshot, policy: &Policy, at: u64, trigger: Trigger, available: u64) {
    snapshot.policy = policy.clone();
    snapshot
        .candidates
        .sort_by(|a, b| a.newest.cmp(&b.newest).then(a.path.cmp(&b.path)));
    let pins = Pins::at_once(policy);
    let freed = units::plan(snapshot, policy, &pins, at);
    let size = |c: &Candidate| {
        c.bytes
            .saturating_sub(freed.get(&c.path).copied().unwrap_or(0))
    };
    let mut remaining = budgets(&snapshot.candidates, &pins, &size);
    for c in &mut snapshot.candidates {
        select(c, (policy, &pins), at, &mut remaining, &size);
    }
    units::supersede(snapshot);
    if under_pressure(policy, trigger, available) {
        relieve(snapshot, (policy, &pins), at, available, &size);
        units::supersede(snapshot);
    }
}
// Remaining bytes per budget, over what this daemon may manage. A pinned
// candidate is the owner's to keep and a protected one cannot be removed
// until a fresh scan, so neither may push another over a budget. One in
// use counts: it is managed, only held back for now.
fn budgets(candidates: &[Candidate], pins: &Pins, size: &dyn Fn(&Candidate) -> u64) -> [u64; 2] {
    let mut remaining = [0u64; 2];
    for c in candidates {
        if let Some(budget) = budget(c.kind)
            && !c.protected
            && !pins.hold(&c.path)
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
    rules: (&Policy, &Pins),
    at: u64,
    remaining: &mut [u64; 2],
    size: &dyn Fn(&Candidate) -> u64,
) {
    if units::band(c.kind) {
        return;
    }
    c.eligible = false;
    if c.protected || c.activity_blocked {
        return;
    }
    if on_request(c.kind) {
        c.reason = Reason::OnRequest;
        return;
    }
    let left = budget(c.kind).map_or(0, |budget| remaining[budget]);
    let (eligible, reason) = decide(c, rules, at, left);
    c.eligible = eligible;
    c.reason = reason;
    if eligible && let Some(budget) = budget(c.kind) {
        remaining[budget] = remaining[budget].saturating_sub(size(c));
    }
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
// After age and budgets, select further cold candidates, oldest last use
// first, until the space already selected and the space available reach the
// target. Pins, protection, activity and the warm window still hold, log
// batches keep their own retention and bands their unit retention. A profile
// adds only what its selected bands do not already free. Removal rechecks the
// actual free space.
fn relieve(
    snapshot: &mut Snapshot,
    (policy, pins): (&Policy, &Pins),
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
        if c.eligible || !spare(c, policy, pins, at) {
            continue;
        }
        c.eligible = true;
        c.reason = Reason::DiskSpaceLow;
        projected = projected.saturating_add(size(c));
    }
}
// Whether free space may select a candidate at `at`: cold, unpinned,
// unprotected, not in use, and neither a log batch, a band nor a kind removed
// only on request. A pressure run goes on to these, oldest first, when what
// it selected falls short at removal.
pub(crate) fn spare(c: &Candidate, policy: &Policy, pins: &Pins, at: u64) -> bool {
    let warm = at.saturating_sub(c.newest) < policy.warm_hours * 3600;
    !(c.protected
        || c.activity_blocked
        || c.kind == Kind::Logs
        || on_request(c.kind)
        || units::band(c.kind)
        || warm
        || pins.hold(&c.path))
}
// Whether an unprotected candidate is selected at `at`, and why.
fn decide(
    c: &Candidate,
    (policy, pins): (&Policy, &Pins),
    at: u64,
    remaining: u64,
) -> (bool, Reason) {
    let age = at.saturating_sub(c.newest);
    if pins.hold(&c.path) {
        return (false, Reason::Pinned);
    }
    if age < policy.warm_hours * 3600 {
        return (false, Reason::Warm);
    }
    let logs = c.kind == Kind::Logs;
    let (days, budget) = match (logs, project_kind(c.kind)) {
        (true, _) => (policy.log_retention_days, 0),
        (false, true) => (policy.retention_days, policy.project_budget_gib * GIB),
        (false, false) => (policy.retention_days, policy.shared_budget_gib * GIB),
    };
    if age >= days * DAY {
        (true, Reason::RetentionExpired)
    } else if !logs && remaining > budget {
        (true, Reason::OverBudget)
    } else {
        (false, Reason::Within)
    }
}
// Whether a selected candidate's last use, measured again at removal, no
// longer supports its selection: inside the warm window, or inside retention
// when retention was the reason. A budget selection needs only the former.
pub(crate) fn used_since(c: &Candidate, policy: &Policy, at: u64, newest: u64) -> bool {
    let age = at.saturating_sub(newest);
    let days = if c.kind == Kind::Logs {
        policy.log_retention_days
    } else {
        policy.retention_days
    };
    age < policy.warm_hours * 3600 || (c.reason == Reason::RetentionExpired && age < days * DAY)
}

#[cfg(test)]
mod tests {
    use super::{
        Candidate, DAY, GIB, Kind, Pins, Policy, Reason, Snapshot, Trigger, plan, replan,
        used_since,
    };
    #[test]
    fn a_pin_holds_what_is_in_it_and_what_it_is_in_and_nothing_beside_it() {
        let policy = Policy {
            excluded_projects: vec!["/home/u/Projects/kept".into()],
            ..Default::default()
        };
        for pins in [Pins::of(&policy), Pins::at_once(&policy)] {
            let hold = |path: &str| pins.hold(path.as_ref());
            assert!(hold("/home/u/Projects/kept") && hold("/home/u/Projects/kept/target"));
            assert!(hold("/home/u/Projects") && hold("/"));
            assert!(!hold("/home/u/Projects/kept-not") && !hold("/home/u/Projects/other/kept"));
        }
        assert!(!Pins::of(&Policy::default()).hold("/".as_ref()));
    }
    fn candidate(name: &str, kind: Kind, gib: u64, age_days: u64, at: u64) -> Candidate {
        let path = format!("/home/u/Projects/{name}");
        Candidate {
            bytes: gib * GIB,
            newest: at - age_days * DAY,
            ..Candidate::of(path.clone(), path, kind)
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
                candidate("logs", Kind::Logs, 40, 3, at),
                candidate("old", Kind::Cargo, 6, 5, at),
                candidate("new", Kind::Cargo, 3, 2, at),
            ],
            ..Default::default()
        };
        plan(&mut snapshot, &policy, at, Trigger::Manual, u64::MAX);
        assert!(selected(&snapshot).is_empty(), "{snapshot:?}");
        // Over budget without them, the oldest goes first as before.
        snapshot
            .candidates
            .push(candidate("more", Kind::NodeModules, 2, 4, at));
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
        let mut held = candidate("held", Kind::Cargo, 200, 6, at);
        held.protected = true;
        let mut snapshot = Snapshot {
            candidates: vec![
                candidate("scratchpad", Kind::Cargo, 337, 5, at),
                held,
                candidate("a", Kind::Cargo, 20, 5, at),
                candidate("b", Kind::NodeModules, 10, 3, at),
            ],
            ..Default::default()
        };
        // 30 GiB the daemon may manage: inside the budget, nothing selected.
        for trigger in [Trigger::Manual, Trigger::Housekeeping, Trigger::Shutdown] {
            let planned = replan(&snapshot, &policy, at, trigger, u64::MAX);
            assert!(selected(&planned).is_empty(), "{trigger:?}: {planned:?}");
        }
        // A cache in use counts: it is managed, only held back for now.
        let mut busy = candidate("busy", Kind::Cargo, 40, 2, at);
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
            candidate("expired", Kind::Cargo, 30, 20, at),
            candidate("cold", Kind::NodeModules, 30, 10, at),
            candidate("cooler", Kind::Cargo, 30, 12, at),
            candidate("recent", Kind::Cargo, 30, 3, at),
            candidate("warm", Kind::Cargo, 40, 0, at),
            candidate("logs", Kind::Logs, 50, 25, at),
            candidate("pinned", Kind::Cargo, 30, 13, at),
            candidate("protected", Kind::Cargo, 30, 13, at),
            candidate("in-use", Kind::Cargo, 30, 13, at),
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
        assert_eq!(reason(&low, "cooler"), Reason::DiskSpaceLow);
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
        let at = 100 * DAY;
        let (mut policy, without) = pressured(at);
        policy.project_budget_gib = 64;
        policy.shared_budget_gib = 8;
        // Old and huge: any other kind would be selected by age, budget and
        // space alike.
        let mut with = without.clone();
        for (name, gib) in [("session-a", 500), ("session-b", 2)] {
            with.candidates
                .push(candidate(name, Kind::AgentScratch, gib, 60, at));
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
                    chosen.candidates.retain(|c| c.kind != Kind::AgentScratch);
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
                    .filter(|c| c.kind == Kind::AgentScratch)
                {
                    assert!(!session.eligible, "{case}");
                    assert_eq!(session.reason, Reason::OnRequest, "{case}");
                }
            }
        }
    }
    #[test]
    fn a_run_past_its_note_limit_says_how_many_more_it_left_out() {
        use super::{Report, Run};
        let noted = |count: usize| {
            let mut run = Run::begun(String::new(), Trigger::Manual, 0);
            for i in 0..count {
                run.note(format!("note {i}"));
            }
            (run.details, run.details_left_out)
        };
        let (all, none) = noted(64);
        assert_eq!((all.len(), all[63].as_str(), none), (64, "note 63", 0));
        assert_eq!(noted(65), (all.clone(), 1));
        assert_eq!(noted(70), (all, 6));
    }
    #[test]
    fn a_cache_chosen_for_space_is_refused_at_removal_only_when_warm_again() {
        let at = 100 * DAY;
        let policy = Policy::default();
        let mut chosen = candidate("cold", Kind::Cargo, 30, 3, at);
        chosen.reason = Reason::DiskSpaceLow;
        // Inside retention is no reason to keep it; inside the warm window is.
        assert!(!used_since(&chosen, &policy, at, at - 2 * DAY));
        assert!(used_since(&chosen, &policy, at, at - 3600));
    }
    #[test]
    fn a_pin_that_leads_to_a_cache_only_later_keeps_its_bytes_out_of_the_budget() {
        let temp = tempfile::tempdir().unwrap();
        let projects = temp.path().canonicalize().unwrap();
        let at = 100 * DAY;
        let make = |name: &str, gib: u64, days: u64| {
            let path = projects.join(name);
            std::fs::create_dir(&path).unwrap();
            Candidate {
                bytes: gib * GIB,
                newest: at - days * DAY,
                ..Candidate::of(path.clone(), path, Kind::Cargo)
            }
        };
        let mut snapshot = Snapshot {
            candidates: vec![make("huge", 100, 3), make("other", 10, 6)],
            ..Default::default()
        };
        // It did not exist when the owner wrote it down.
        let policy = Policy {
            excluded_projects: vec![projects.join("future_link")],
            ..Default::default()
        };
        std::os::unix::fs::symlink(projects.join("huge"), projects.join("future_link")).unwrap();
        for trigger in [Trigger::Manual, Trigger::Shutdown, Trigger::Pressure] {
            plan(&mut snapshot, &policy, at, trigger, u64::MAX);
            assert!(selected(&snapshot).is_empty(), "{trigger:?}: {snapshot:?}");
            let huge = (snapshot.candidates.iter()).find(|c| c.path.ends_with("huge"));
            assert_eq!(huge.unwrap().reason, Reason::Pinned, "{trigger:?}");
        }
    }
}
