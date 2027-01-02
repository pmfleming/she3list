//! How everything stands now. Unknown stays unknown: `None` never means no.
use crate::{
    building::{BackgroundBuild, Battery, BuildSettings, Power},
    runs::{JobState, Lane, Phase},
    software::{Applications, ToolReport},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemState {
    pub active: Option<String>,
    pub booted: Option<String>,
    /// What the next boot starts, as the profile says.
    pub profile: Option<String>,
    /// Known only when no change of the system is under way.
    pub staged_for_next_boot: Option<bool>,
    pub staged_since: Option<u64>,
    /// A change of the system is under way, or was interrupted.
    pub pending_transaction: bool,
    pub last_successful_check: Option<u64>,
    pub errors: Vec<String>,
}

/// The system and configuration that the last rebuild approved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub valid: Option<bool>,
    pub approved_at: Option<u64>,
    pub revision: Option<String>,
    /// Why it is not valid.
    pub reasons: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputPolicy {
    /// A person moves it.
    Manual,
    /// The configuration names the commit.
    FixedRevision,
    /// It moves with an update, after a wait.
    Delayed,
}

/// What `flake.lock` says. It does not say that it is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedInput {
    pub name: String,
    pub reference: Option<String>,
    pub revision: Option<String>,
    /// The date of the commit, and not of its installation.
    pub revision_at: Option<u64>,
    pub policy: InputPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Inputs {
    Known(Vec<LockedInput>),
    Unknown { why: String },
}

/// The repository of the configuration, looked at without fetching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub revision: Option<String>,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    /// Against what was fetched last. `None` when the history is not complete.
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    pub dirty: bool,
    pub shallow: bool,
    pub observed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepositoryState {
    Known(Repository),
    Unknown { why: String },
}

/// The same tool as a package of the system. Both can be installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallback {
    pub scope: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolState {
    pub report: ToolReport,
    /// `None`: nobody knows what the system has installed.
    pub fallbacks: Option<Vec<Fallback>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub unit: String,
    pub next_at: Option<u64>,
    pub last_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timers {
    Known(Vec<Timer>),
    Unknown { why: String },
}

/// What the worker finds on the system. It changes nothing and waits for no lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub observed_at: u64,
    pub system: SystemState,
    pub baseline: Baseline,
    pub inputs: Inputs,
    pub tools: Vec<ToolState>,
    pub timers: Timers,
    pub repository: RepositoryState,
    /// Where the configuration is.
    pub configuration: String,
    pub applications: Applications,
    /// When the computer builds by itself. `None`: it cannot be read.
    pub builds: Option<BuildSettings>,
    /// What it runs on now. Whoever asks a person to confirm an update says it when that is the
    /// battery.
    pub power: Power,
    pub battery: Battery,
}

/// A problem that no later run has solved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenIssue {
    pub run_id: String,
    pub lane: Lane,
    pub component: String,
    pub incident: Option<String>,
    pub error: String,
    pub failed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reported {
    Known(Box<Report>),
    /// An update was installed, see [`UpdateState::awaits_restart`]. Nothing is wrong: where
    /// the installation is under way or was cut short, this is `Known`, and
    /// [`SystemState::pending_transaction`] says so.
    AwaitsRestart,
    /// The rest of the overview is there all the same.
    Unknown {
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    pub report: Reported,
    pub history_available: bool,
    pub history_error: Option<String>,
    /// The latest come first, 50 at most.
    pub issues: Vec<OpenIssue>,
    /// How many there are.
    pub issue_total: u32,
}

/// The last run of one lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateJob {
    pub lane: Lane,
    pub operation: String,
    pub status: JobState,
    /// `None`: what was written down cannot be read, and `error` says why.
    pub phase: Option<Phase>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

/// What is under way, for whoever only wants to know that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateState {
    /// The worker has been here: its folder is there.
    pub available: bool,
    pub jobs: Vec<UpdateJob>,
    /// The jobs are the last ones that could be read.
    pub error: Option<String>,
    /// When the computer builds by itself. `None`: it cannot be read. The switch for it is drawn
    /// from here, beside [`background`](Self::background), so that both are of one answer.
    ///
    /// **`in_background` is off and the build is [`Begun`](crate::building::BuildState::Begun): a
    /// stop is still owed.** Root's program was ended before it came to that, or the build is
    /// just ending. Whoever shows the switch asks again by itself, with
    /// [`StopWarning::Accepted`](crate::building::StopWarning::Accepted): the person has given
    /// that word already, and a switch that is off offers nothing to press. It does no harm
    /// where the build ends anyway, and once for each time that this is told is enough.
    pub builds: Option<BuildSettings>,
    /// The build that the computer began by itself last. `None`: there was none yet, or it
    /// cannot be read.
    pub background: Option<BackgroundBuild>,
    /// **An update was installed, and everything else is known again after the restart.** The
    /// programs of root are the new ones by now, and this session is the one from before. So
    /// nothing else is said here: no job, no error and no build, and nothing that could be
    /// taken for a failure. "Reboot" works, and is refused as root would refuse it. That is so
    /// only after an installation that changed the api. Whether one was cut short is in the
    /// [`Overview`].
    pub awaits_restart: bool,
    /// Another number means: the history is another one, ask again.
    pub history: u64,
    pub state_directory: String,
}
