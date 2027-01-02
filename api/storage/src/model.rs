//! What the daemon answers with.
//!
//! Times are seconds since 1970, and sizes are bytes.
use std::{
    ops::RangeInclusive,
    path::{Component, PathBuf},
};

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Refused, Rule},
};

/// What goes on, and everything that is small.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// `None`: nothing is under way.
    pub work: Option<Work>,
    /// Why the last work did not come to its end, or what of it was not saved. After a cleanup
    /// that did what it should, it says so first. A sentence.
    pub error: Option<String>,
    pub policy: Policy,
    /// Why the daemon has switched off everything that it does by itself, which `policy`
    /// shows: it is not certain what the owner has saved last. It stays off until somebody
    /// saves a policy, also the same one. A sentence. `None`: it has not.
    pub switched_off: Option<String>,
    /// The file system that holds the home folder, as it is now. `None`: it does not say.
    pub live: Option<Space>,
    /// The `revision` of [`Inventory`](crate::storage::Inventory). Another one means: ask
    /// again.
    pub inventory: Option<String>,
    /// The `id` of the newest entry of [`History`](crate::storage::History). Another one
    /// means: ask again.
    pub last_run: Option<String>,
    /// What the cleanup at the end of the session would take now. It can be more than the
    /// inventory shows as eligible: things are older by now, and what was in use when it was
    /// measured is looked at again then. `None`: it is off, or nothing was measured.
    pub at_shutdown: Option<Selection>,
    /// Why nothing can be removed here at all, also when a person asks for it: the system does
    /// not do what a removal needs to be safe. A sentence. `None`: it can.
    pub cannot_clean: Option<String>,
    /// What cleanups have taken out of caches and not deleted to the end. At most 64, and
    /// those that wait for more than a cleanup first. It shows also where nothing can be
    /// removed.
    pub leftovers: Vec<Leftover>,
    /// How many more of them there are. They can be named by their `owner` all the same.
    pub leftovers_left_out: usize,
    /// Why not all of the room is kept on the disk for cleaning it when it is full, so that a
    /// full disk may not be cleaned. It was full already, or something that is not the daemon's
    /// is in the place for it, which the daemon leaves as it is. It is so now, or was before
    /// the work that goes on. A sentence. `None`: it is kept.
    pub no_reserve: Option<String>,
    /// Advice about what the daemon measures and never deletes, as the last inventory found
    /// it.
    pub advisories: Vec<Advisory>,
}

/// An inventory or a cleanup that is under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    /// What it does now. A cleanup also measures, before or after.
    pub doing: Doing,
    pub begun_by: BegunBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Doing {
    /// Measures, and removes nothing.
    Inventory,
    Cleanup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BegunBy {
    /// Somebody asked for it.
    Person,
    /// The daemon, by itself.
    Schedule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub bytes: u64,
    pub candidates: usize,
}

/// Something that is not in its cache any more, and still on the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leftover {
    /// Where it was. `None`: that is not known, or is written on a disk that is away.
    pub path: Option<PathBuf>,
    /// Where it is now.
    pub at: PathBuf,
    /// What it was. `None` as for `path`.
    pub kind: Option<Kind>,
    /// The `project` that it was of. A cleanup that names owners reaches it by this one.
    pub owner: Option<PathBuf>,
    pub waits_for: WaitsFor,
}

/// What has to happen before something is deleted that is not in its cache any more, or is
/// back in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitsFor {
    /// The next cleanup of its owner or of everybody, which a person asks for or, when it
    /// begins by itself, the policy permits. It is deleted before anything else, however old
    /// or large it is and however much space is free.
    Cleanup,
    /// `units_enabled` of the policy to be on again: it is of a unit inside a Cargo profile, and
    /// while that is off nobody takes one, also no person.
    UnitsEnabled,
    /// A person who names its owner: it is of an agent session.
    Request,
    /// The owner to keep it no longer: the place where it was is pinned.
    Unpinning,
    /// Its old place, where something else is by now, or which is not known. It is not what was
    /// measured, nobody had compared it yet, or it was not to go after all, as an agent session
    /// that came into use. The daemon never deletes it, and puts it back when that can be done.
    Place,
    /// The disk that it is on, which is not mounted where it was.
    Disk,
}

/// A file system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub total: u64,
    /// What counts as allocated, with the blocks that only root may fill.
    pub used: u64,
    /// What the user can still write.
    pub available: u64,
}

/// What the owner lets the daemon do, and the limits it does it by.
///
/// Each of the three switches is off until the owner saves a policy with it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    /// Clean when the session ends: the person logs out or turns the machine off. Not when
    /// only the daemon is stopped or started anew, and not when it cannot tell.
    pub shutdown_enabled: bool,
    /// Clean during the session, when space is low and as housekeeping.
    pub auto_enabled: bool,
    pub project_budget_gib: u64,
    pub shared_budget_gib: u64,
    /// Less available space than this is pressure.
    pub min_free_gib: u64,
    /// A cleanup under pressure stops when this much is available. At least `min_free_gib`.
    pub target_free_gib: u64,
    /// What was used within these hours is never eligible.
    pub warm_hours: u64,
    pub retention_days: u64,
    pub log_retention_days: u64,
    /// Absolute paths. Nothing below them is ever eligible, and nothing that they are in. At most
    /// [`MOST_EXCLUDED`](Self::MOST_EXCLUDED). The daemon keeps where a path leads to: a link is
    /// answered with its target. One that leads nowhere breaks a rule.
    pub excluded_projects: Vec<PathBuf>,
    /// Remove units that nobody uses any more from inside Cargo profiles that are in use. It
    /// holds for every cleanup, also one that a person asks for.
    pub units_enabled: bool,
    /// How long nobody has used such a unit. Reads are written down about once a day, so
    /// less than two days cannot be shown.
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
            excluded_projects: Vec::new(),
            units_enabled: false,
            unit_retention_days: 7,
        }
    }
}

impl Policy {
    pub const PROJECT_BUDGET_GIB: RangeInclusive<u64> = 1..=4096;
    pub const SHARED_BUDGET_GIB: RangeInclusive<u64> = 1..=1024;
    pub const FREE_GIB: RangeInclusive<u64> = 1..=65536;
    pub const WARM_HOURS: RangeInclusive<u64> = 1..=720;
    pub const RETENTION_DAYS: RangeInclusive<u64> = 1..=365;
    pub const UNIT_RETENTION_DAYS: RangeInclusive<u64> = 2..=365;
    pub const MOST_EXCLUDED: u32 = 128;

    /// Whether the numbers and paths are within the limits above. The daemon asks this, and
    /// whoever lets a person write a policy can ask it first.
    ///
    /// # Errors
    /// The first field that breaks a rule, as the daemon refuses it.
    pub fn check<E>(&self) -> Result<(), Refused<E>> {
        let numbers = [
            (
                field_name!("project_budget_gib"),
                self.project_budget_gib,
                Self::PROJECT_BUDGET_GIB,
            ),
            (
                field_name!("shared_budget_gib"),
                self.shared_budget_gib,
                Self::SHARED_BUDGET_GIB,
            ),
            (
                field_name!("min_free_gib"),
                self.min_free_gib,
                Self::FREE_GIB,
            ),
            (
                field_name!("target_free_gib"),
                self.target_free_gib,
                Self::FREE_GIB,
            ),
            (field_name!("warm_hours"), self.warm_hours, Self::WARM_HOURS),
            (
                field_name!("retention_days"),
                self.retention_days,
                Self::RETENTION_DAYS,
            ),
            (
                field_name!("log_retention_days"),
                self.log_retention_days,
                Self::RETENTION_DAYS,
            ),
            (
                field_name!("unit_retention_days"),
                self.unit_retention_days,
                Self::UNIT_RETENTION_DAYS,
            ),
        ];
        for (field, number, allowed) in numbers {
            within(field, number, &allowed)?;
        }
        if self.target_free_gib < self.min_free_gib {
            let other = field_name!("min_free_gib");
            return broken(field_name!("target_free_gib"), Rule::Against { other });
        }
        let excluded = field_name!("excluded_projects");
        let most = Self::MOST_EXCLUDED;
        if self.excluded_projects.len() > most as usize {
            return broken(excluded, Rule::Length { least: 0, most });
        }
        let plain = |path: &PathBuf| {
            path.is_absolute() && !path.components().any(|it| it == Component::ParentDir)
        };
        if !self.excluded_projects.iter().all(plain) {
            return broken(excluded, Rule::Form);
        }
        Ok(())
    }
}

fn within<E>(
    field: FieldName,
    number: u64,
    allowed: &RangeInclusive<u64>,
) -> Result<(), Refused<E>> {
    if allowed.contains(&number) {
        return Ok(());
    }
    let limit = |number: u64| i64::try_from(number).unwrap_or(i64::MAX);
    let (least, most) = (limit(*allowed.start()), limit(*allowed.end()));
    broken(field, Rule::Range { least, most })
}

const fn broken<E>(field: FieldName, rule: Rule) -> Result<(), Refused<E>> {
    Err(Refused::Invalid { field, rule })
}

/// What was measured last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    /// Another one for every inventory and for every change of the policy. A cleanup names
    /// the one that a person has looked at.
    pub revision: String,
    pub scanned_at: u64,
    /// Whether nothing was left out. `errors` says what.
    pub complete: bool,
    /// The file system that holds the home folder, when the inventory began.
    pub filesystem: Space,
    /// How the rows with the category `ManagedElsewhere` were measured.
    pub observed: Option<Observed>,
    /// The largest first.
    pub usage: Vec<Usage>,
    /// What could be removed, whether it is eligible now or not.
    pub candidates: Vec<Candidate>,
    /// Sentences, at most 64.
    pub errors: Vec<String>,
    /// Sentences about folders that are only measured, at most 16.
    pub observation_notes: Vec<String>,
}

/// When and how the folders were measured that others manage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    pub measured_at: u64,
    /// With the large budget of the inventory that the daemon makes by itself. The quick ones
    /// take its rows over for a day.
    pub thorough: bool,
    pub roots: Vec<PathBuf>,
}

/// How much is in one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub path: PathBuf,
    pub category: Category,
    pub bytes: u64,
    /// It is at least this much.
    pub partial: bool,
    /// How many entries could not be read.
    pub unreadable: usize,
    /// Earlier than the inventory when the row was taken over from an older one.
    pub measured_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Category {
    /// Everything below a workspace, source and caches.
    Projects,
    /// Caches that projects share.
    Shared,
    /// It could not be measured as a cache, and is left alone.
    Preserved,
    /// Evidence of quality runs, which is kept.
    QualityRuns,
    /// Temporary files of agent sessions.
    AgentScratch,
    /// Others decide about it. The daemon only measures.
    ManagedElsewhere,
    /// The rest of the file system that holds the home folder: what it counts as used, less
    /// every byte that was measured on it. Exactly one row, with the mount point as its path.
    NotMeasured,
}

/// Something that could be removed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub path: PathBuf,
    /// Whose it is: the checkout, the folder of a shared cache, or the session itself.
    pub project: PathBuf,
    pub kind: Kind,
    pub bytes: u64,
    /// The last time that anything in it was written or read.
    pub newest: u64,
    /// Names what was measured. Before anything is removed it is measured again, and has to
    /// be the same.
    pub fingerprint: u64,
    /// A cleanup would take it now.
    pub eligible: bool,
    /// Only another inventory can change that it stays.
    pub protected: bool,
    /// It was in use when it was measured.
    pub activity_blocked: bool,
    pub reason: Reason,
    /// How many units, for `CargoUnits` and `CargoIncremental` alone.
    pub units: Option<usize>,
}

impl Candidate {
    /// One that was not measured and not judged.
    #[must_use]
    pub fn of(path: impl Into<PathBuf>, project: impl Into<PathBuf>, kind: Kind) -> Self {
        Self {
            path: path.into(),
            project: project.into(),
            kind,
            bytes: 0,
            newest: 0,
            fingerprint: 0,
            eligible: false,
            protected: false,
            activity_blocked: false,
            reason: Reason::NotJudged,
            units: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// Downloads of npm, npx or bun.
    Node,
    NodeModules,
    Gradle,
    /// Downloads of pip.
    Python,
    /// Browsers of Playwright.
    Playwright,
    /// Crates as Cargo has downloaded and unpacked them.
    CargoRegistry,
    /// A Cargo profile in a workspace.
    Cargo,
    /// A Cargo profile that several projects use.
    CargoShared,
    /// What `cargo doc` and criterion write.
    CargoAux,
    /// Units that nobody uses any more, inside a Cargo profile. Their bytes are in those of
    /// the profile too.
    CargoUnits,
    /// The same for incremental sessions of the compiler.
    CargoIncremental,
    /// Logs whose producer says that they are complete.
    Logs,
    /// The temporary files of one agent session. Never eligible: only a cleanup that names it
    /// takes it.
    AgentScratch,
}

/// Why a candidate is eligible, or why it is not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// Nobody has looked yet.
    NotJudged,

    // Eligible.
    /// Nobody has used it for as long as the policy keeps such things.
    RetentionExpired,
    /// All of these together are over their budget, and this is the oldest.
    OverBudget,
    /// Space is low, and nobody has used it within the warm hours.
    DiskSpaceLow,
    /// Nobody has used these units for as long as the policy keeps them.
    UnitsCold,

    // Not eligible.
    /// The owner keeps it.
    Pinned,
    /// It was used within the warm hours.
    Warm,
    /// Neither old enough nor over the budget.
    Within,
    /// It is an agent session.
    OnRequest,
    Held(Held),

    // Not eligible, and only about units.
    UnitsOff,
    /// The policy has other numbers now than when they were measured.
    UnitsStale,
    UnitsRecent,
    /// The profile that they are in goes as a whole.
    WholeProfile,
    ProfileHeld(Held),
    ProfileNotMeasured,
}

/// What kept something from being judged by its age.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Held {
    /// A build is going on, or its lock cannot be had.
    Building,
    /// Programs that write such a cache are running.
    ToolsActive,
    /// An agent session is using it.
    SessionInUse,
    /// There is source in it that Git tracks, or Git does not say.
    TrackedSource,
    /// A sentence.
    NotMeasured(String),
}

/// One cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub trigger: Trigger,
    pub started_at: u64,
    /// 0 while it is going on.
    pub finished_at: u64,
    pub reclaimed: u64,
    /// How many files.
    pub removed: usize,
    /// How many candidates were left as they are, or not taken whole.
    pub skipped: usize,
    /// It stopped before it was done: somebody cancelled it, the daemon ended, or `timed_out`.
    pub cancelled: bool,
    pub timed_out: bool,
    /// Why a cleanup that the daemon began by itself could not run. Nothing was deleted then.
    /// A sentence.
    pub error: Option<String>,
    /// Sentences. The first 64.
    pub details: Vec<String>,
    /// How many more there were.
    pub details_left_out: usize,
    /// What this cleanup took only a part of, or has not deleted to the end.
    pub partial: Vec<PathBuf>,
}

impl Run {
    /// One that begins now.
    #[must_use]
    pub fn begun(id: String, trigger: Trigger, started_at: u64) -> Self {
        Self {
            id,
            trigger,
            started_at,
            finished_at: 0,
            reclaimed: 0,
            removed: 0,
            skipped: 0,
            cancelled: false,
            timed_out: false,
            error: None,
            details: Vec::new(),
            details_left_out: 0,
            partial: Vec::new(),
        }
    }
}

/// What began a cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    /// A person has looked at an inventory and asked for it.
    Manual,
    /// The end of the session.
    Shutdown,
    /// Less space than `min_free_gib`.
    Pressure,
    /// The regular one, while there is enough space.
    Housekeeping,
}

impl Trigger {
    /// Nobody has looked at what it takes. It decides by itself, and looks at every lock and
    /// program again before it removes something.
    #[must_use]
    pub fn unattended(self) -> bool {
        self != Self::Manual
    }

    /// Whether the policy lets it remove anything.
    #[must_use]
    pub const fn permitted(self, policy: &Policy) -> bool {
        match self {
            Self::Manual => true,
            Self::Shutdown => policy.shutdown_enabled,
            Self::Pressure | Self::Housekeeping => policy.auto_enabled,
        }
    }
}

/// Advice about something that the daemon measures and never deletes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advisory {
    pub about: About,
    pub count: u64,
    /// `None`: nobody measured how large they are.
    pub bytes: Option<u64>,
    /// The parts with the most of them first, at most 8.
    pub details: Vec<Detail>,
    /// Not everything was read.
    pub partial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum About {
    /// What keeps store paths of Nix from being collected.
    NixGcRoots(RootsIn),
}

/// Where the roots are, in the order that they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RootsIn {
    /// Below a workspace.
    Workspace,
    /// Below `/tmp`.
    Tmp,
    /// Elsewhere in the home folder.
    Home,
    Elsewhere,
    /// The place is gone. Nix lets go of it at its next collection.
    Dangling,
    /// The link or its place cannot be read.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    pub path: PathBuf,
    pub count: u64,
    pub bytes: Option<u64>,
}
