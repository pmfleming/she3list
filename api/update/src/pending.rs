//! What an update would change now. The worker finds it out again before it acts.
use serde::{Deserialize, Serialize};

/// One thing that an update would advance: a base input, a package or an AI tool.
///
/// The worker also stores it as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingItem {
    /// `input:NAME`, `package:NAME` or `tool:NAME`, the same at every check.
    pub key: String,
    pub kind: String,
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    /// What exactly is meant, when the version alone does not say it.
    #[serde(default)]
    pub target: Option<String>,
    /// The dates of the commits, for a base input.
    #[serde(default)]
    pub from_at: Option<u64>,
    #[serde(default)]
    pub to_at: Option<u64>,
    /// `stable`, `unstable`, the name of a package source, or `provider`.
    pub channel: String,
    pub behind_days: Option<u64>,
    /// When a check first saw the newer version, for a version without a date.
    pub since: Option<u64>,
}

/// A newer version that still has to wait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingItem {
    pub key: String,
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub eligible_at: u64,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub behind_days: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSet {
    pub schema_version: u32,
    /// Names the items and their targets. Empty when nothing is pending.
    pub id: String,
    pub checked_at: Option<u64>,
    /// The one that is most days behind comes first.
    pub items: Vec<PendingItem>,
    pub waiting: Vec<WaitingItem>,
    /// What could not be read. Its items may be missing.
    pub errors: Vec<String>,
}

impl PendingSet {
    #[must_use]
    pub fn most_behind(&self) -> Option<&PendingItem> {
        self.items.iter().max_by_key(|it| it.behind_days)
    }
}

/// A set that can be asked for. `without` is what was left out because it blocked the last one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// What [`Action::Update`](crate::params::Action::Update) takes.
    pub id: String,
    pub without: Option<String>,
    pub items: Vec<PendingItem>,
}

/// 16 hexadecimal digits in lower case, as [`PendingSet::id`] and [`Plan::id`] have them.
#[must_use]
pub fn valid_plan(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|it| matches!(it, b'0'..=b'9' | b'a'..=b'f'))
}

crate::runs::named!(
    /// How the last update ended, or that it goes on.
    AttemptOutcome {
        Running => "running",
        Activated => "activated",
        /// Something changed before it failed.
        Partial => "partial",
        Failed => "failed",
        /// It was not begun.
        Refused => "refused",
        Interrupted => "interrupted",
        /// The build was stopped because the battery became low. The same plan can be asked
        /// for again.
        BatteryLow => "battery-low",
    }
);

crate::runs::named!(
    /// Where the last update is, or where it ended.
    AttemptStep {
        Versions => "versions",
        Build => "evaluate and build",
        Switch => "switch",
        Tools => "tools",
        Done => "done",
    }
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    /// The `key` of the item that is to blame. There is a plan without it.
    pub item: Option<String>,
    pub name: Option<String>,
    /// What could not be built.
    pub derivation: Option<String>,
    /// The lock of the configuration that it belongs to.
    pub lock: Option<String>,
    pub reason: String,
}

/// The last update that was asked for. The worker also stores it as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub schema_version: u32,
    pub plan: String,
    pub items: Vec<PendingItem>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub outcome: AttemptOutcome,
    pub step: AttemptStep,
    /// Whether the system or a tool is another one now.
    pub changed: bool,
    pub error: Option<String>,
    pub blocker: Option<Blocker>,
    pub system_before: Option<String>,
    pub system_after: Option<String>,
    pub restart_needed: Option<bool>,
}
