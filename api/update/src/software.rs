//! What is installed, and which release there is.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The newest release that a provider offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Option<String>,
    /// The `https` address that was asked.
    pub source: String,
    pub checked_at: Option<u64>,
    pub attempted_at: Option<u64>,
    /// The last check was too long ago, or it failed.
    pub stale: bool,
    pub error: Option<String>,
}

/// A package as the running system names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    /// `system`, or `user:` and a name.
    pub scope: String,
    pub name: String,
    pub version: Option<String>,
    pub package_id: Option<String>,
    pub store_path: Option<String>,
    pub desktop_ids: Vec<String>,
    /// `command-line`, `system` or `local-helper`.
    pub kind: Option<String>,
    pub vendor_tool: Option<String>,
    /// `nixos`, `vendor`, `self-updater`, `local` or `unknown`.
    pub update_route: Option<String>,
    pub channel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub package: Package,
    pub release: Option<Release>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub active_system: String,
    pub observed_at: u64,
    /// At most 512 of them.
    pub packages: Vec<Installed>,
    /// How many there are.
    pub total: u32,
}

/// What the running system says is installed. That nobody knows is never an empty list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Applications {
    Known(Inventory),
    Unknown { why: String },
}

/// For a catalog of applications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Software {
    pub applications: Applications,
    pub tools: Vec<ToolReport>,
}

/// An AI tool. It is updated by itself, beside the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Codex,
    Antigravity,
    Pi,
    T3,
}

impl Tool {
    pub const ALL: [Self; 5] = [
        Self::Claude,
        Self::Codex,
        Self::Antigravity,
        Self::Pi,
        Self::T3,
    ];
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Pi => "pi",
            Self::T3 => "t3",
        }
    }
}

impl std::fmt::Display for Tool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolPhase {
    #[default]
    NeverChecked,
    Checking,
    Building,
    Available,
    Current,
    Activated,
    Held,
    Failed,
}

impl ToolPhase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NeverChecked => "never-checked",
            Self::Checking => "checking",
            Self::Building => "building",
            Self::Available => "available",
            Self::Current => "current",
            Self::Activated => "activated",
            Self::Held => "held",
            Self::Failed => "failed",
        }
    }
}

/// The installed tool beside the newest release. `None` of it means: nobody can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comparison {
    /// Nothing is installed.
    Available,
    /// The release is newer.
    Newer,
    /// The installed one is newer.
    Ahead,
    /// The same version, built from something else.
    Rebuild,
    Current,
}

/// Somebody went back to an earlier version, and it is kept until they say otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub since: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRelease {
    pub version: String,
    pub source: String,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildFailure {
    pub derivation: Option<String>,
    pub error: String,
    /// It fails again until what it is made of changes.
    pub deterministic: bool,
    pub first_failed_at: u64,
    pub last_failed_at: u64,
    pub attempts: u32,
    pub retry_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolReport {
    pub tool: Tool,
    pub phase: ToolPhase,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub latest_first_seen: Option<u64>,
    pub latest_release: Option<ToolRelease>,
    pub comparison: Option<Comparison>,
    /// Who the installed one comes from: `vendor` or `bootstrap`.
    pub origin: String,
    pub last_activation: Option<u64>,
    pub last_successful_check: Option<u64>,
    pub last_attempt: Option<u64>,
    pub hold: Option<Hold>,
    /// Nobody has looked for a release for too long.
    pub stale: bool,
    pub error: Option<String>,
    pub build_failure: Option<BuildFailure>,
}

/// How a package is chosen. `stable` and `component` wait, the others do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyLane {
    Stable,
    Ai,
    Local,
    Component,
}

/// The worker also stores it as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub package: String,
    pub source: String,
    pub architecture: String,
    pub lane: PolicyLane,
    pub wait_seconds: u64,
    /// The one release that is wanted, whatever comes after it.
    pub pin: Option<String>,
}

/// Where the age of a version comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgeBasis {
    /// Its source says when it was published.
    PackagePublication,
    /// The source does not, so it counts from the check that first saw it.
    FirstObservation,
}

/// A version that a source offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub package: String,
    pub source: String,
    pub version: String,
    pub release: String,
    pub available_since: u64,
    pub age_basis: AgeBasis,
    /// Later ones have a larger number. Versions are not compared.
    pub sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Availability {
    pub candidates: Vec<Candidate>,
    /// For each source.
    pub checked_at: BTreeMap<String, u64>,
    pub errors: BTreeMap<String, String>,
}

/// How far an installed version is behind the newest one that was seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Behind {
    /// 0: it is the newest one. `None`: nobody can say.
    pub days: Option<u64>,
    pub latest: String,
    pub since: Option<u64>,
}

/// A release that a package can be pinned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub release: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagePolicy {
    /// Goes with a change, so that nobody changes what they have not seen.
    pub revision: u64,
    pub policy: Policy,
    /// The newest comes first, 100 at most.
    pub choices: Vec<Choice>,
    pub sources: Vec<String>,
    /// For a package that is an AI tool as well.
    pub tool: Option<ToolReport>,
}
