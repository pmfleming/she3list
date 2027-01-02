//! The systems that can still be started, and what each has in it.
use crate::{
    pending::{Attempt, PendingSet, Plan},
    refusals::WhyNot,
    runs::JobStatus,
    software::{Availability, Behind, Package, Policy, ToolReport},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generation {
    pub id: u64,
    pub system: String,
    pub created_at: Option<u64>,
    pub active: bool,
    pub booted: bool,
    pub next_boot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub generation: Generation,
    /// What the search finds on the page that was asked about. `None`: nothing was searched,
    /// or nobody wrote down what is in this one.
    pub matches: Option<u32>,
}

/// The last run of the system lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobSeen {
    Recorded(Box<JobStatus>),
    NotRecorded,
    Unreadable { why: String },
}

/// Whether what was installed needs another start of the computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restart {
    pub needed: bool,
    /// `kernel`, `initrd`, `kernel-modules`, `systemd`.
    pub changed: Vec<String>,
    pub running_kernel: Option<String>,
    pub installed_kernel: Option<String>,
    pub booted_kernel: Option<String>,
}

/// What an update would do now, and whether it can.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextUpdate {
    pub pending: PendingSet,
    /// What can be asked for. The worker looks again before it begins.
    pub plans: Vec<Plan>,
    pub attempt: Option<Attempt>,
    pub job: JobSeen,
    pub blocked: Option<WhyNot>,
    /// An earlier change was interrupted, and can be put right.
    pub recovery: bool,
    pub checked_at: Option<u64>,
    pub restart: Restart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generations {
    /// Names the list. It goes with the question for the next page and for one of them.
    pub revision: String,
    pub items: Vec<Listed>,
    pub total: u32,
    pub next_offset: Option<u32>,
    /// On the first page only.
    pub next_update: Option<Box<NextUpdate>>,
}

crate::runs::named!(
    /// Which part of one system is asked for.
    Page {
        System => "system",
        /// What is made here.
        Local => "local",
        Applications => "applications",
        Libraries => "libraries",
        Changes => "changes",
        /// What keeps the configuration from moving.
        Locks => "locks",
    }
);

/// A commit and its date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub revision: String,
    pub at: u64,
}

crate::runs::named!(Channel {
    /// A branch of a release.
    Stable => "stable",
    Unstable => "unstable",
    Pinned => "pinned",
    /// Not from a place whose branches are known.
    Custom => "custom",
});

/// One base input. The days are between commits: 0 when the installed one is the newest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseInput {
    pub name: String,
    pub title: String,
    pub follows: String,
    pub channel: Channel,
    pub pinned: bool,
    pub installed: Option<Point>,
    pub latest: Option<Point>,
    /// The newest one that has waited long enough and is newer than the installed one.
    pub eligible: Option<Point>,
    /// When `latest` has waited long enough.
    pub eligible_at: Option<u64>,
    pub behind_days: Option<u64>,
    pub checked_at: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemPart {
    pub name: String,
    pub version: Option<String>,
    /// The package that it is, for its policy.
    pub package: Option<String>,
    pub input: Option<BaseInput>,
    /// Which one runs, when the version is of the one that is installed.
    pub running: Option<String>,
    pub behind: Option<Behind>,
}

/// A package made here, beside the folder that it is made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocalComparison {
    Compared {
        repository: String,
        version: Option<String>,
        revision: String,
        dirty: bool,
        source_hash: String,
        /// `None`: what it was made from was not written down.
        unchanged: Option<bool>,
    },
    /// Nobody wrote down where it comes from.
    NotMapped,
    Failed {
        repository: String,
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageRow {
    pub package: Package,
    /// For what is made here, in the running system.
    pub comparison: Option<LocalComparison>,
    pub behind: Option<Behind>,
}

/// One change that led to a system: a rebuild by hand, or going back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// `rollback`, or `None` for a rebuild by hand.
    pub operation: Option<String>,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub status: Option<String>,
    pub outcome: Option<String>,
    pub exit_code: Option<i32>,
    pub deployed: Option<bool>,
    pub system_before: Option<String>,
    pub system_after: Option<String>,
    pub failed_stage: Option<String>,
    pub error: Option<String>,
    pub log: Option<String>,
}

/// What the configuration says about a lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// The input, package or tool that it is about.
    pub what: String,
    /// Needed when one name has several locks.
    #[serde(default)]
    pub kind: Option<String>,
    pub why: String,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default)]
    pub review_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub summary: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
    pub name: String,
    /// `pinned-commit`, `local-patch`, `override`, `custom-build`, `package-pin` or
    /// `tool-hold`, and `declared` for a declaration that fits nothing.
    pub kind: String,
    pub detail: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub since: Option<u64>,
    pub declaration: Option<Declaration>,
    /// What it did to the last update, when it was in its way.
    pub effect: Option<Effect>,
}

/// Why there is nothing on a page. It is not the same as an empty one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPage {
    /// Nobody wrote it down when this system was made.
    NotRecorded,
    /// It is about the running system only.
    OnlyRunning,
    Failed {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageContent {
    System {
        parts: Vec<SystemPart>,
        /// For the running system.
        restart: Option<Restart>,
        inputs_error: Option<String>,
    },
    /// Of [`Page::Local`] and [`Page::Applications`].
    Packages(Vec<PackageRow>),
    /// The paths in the store.
    Libraries(Vec<String>),
    Changes {
        /// The newest comes first, 20 at most.
        changes: Vec<Change>,
        /// What ran before this one, for the running system.
        previous_system: Option<String>,
    },
    Locks(Vec<Lock>),
    Nothing(NoPage),
}

/// What is known about updates of the packages on a page, for the running system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Updates {
    /// `None`: it cannot be read.
    pub availability: Option<Availability>,
    pub policies: Vec<Policy>,
    pub tools: Vec<ToolReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationPage {
    pub revision: String,
    pub generation: Generation,
    pub page: Page,
    pub content: PageContent,
    pub total: u32,
    pub next_offset: Option<u32>,
    pub updates: Option<Updates>,
}
