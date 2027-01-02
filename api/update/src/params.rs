//! What is asked for. A daemon checks the rules that stand here.
use crate::{
    building::PowerWarning,
    generations::Page,
    runs::{Lane, Outcome},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutcomeFilter {
    /// Everything that somebody should look at.
    Problems,
    Is(Outcome),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryParams {
    /// Words, and `before:`, `after:` or `on:` with a date. 512 bytes at most.
    pub query: String,
    /// From the page before.
    pub cursor: Option<String>,
    /// This run only, whatever the rest says.
    pub run_id: Option<String>,
    /// 1 to 100. `None` is 50.
    pub limit: Option<u32>,
    pub lane: Option<Lane>,
    pub outcome: Option<OutcomeFilter>,
    /// Two runs at most, see [`HistoryPage`](crate::history::HistoryPage::retain_through).
    pub anchor_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogParams {
    pub run_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationsParams {
    /// What `query` is searched on.
    pub page: Page,
    /// 200 bytes at most.
    pub query: String,
    /// 10 000 at most.
    pub offset: u32,
    /// Of the page before. Another list by now is refused.
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationParams {
    pub generation: u64,
    pub page: Page,
    pub query: String,
    pub offset: u32,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyParams {
    /// 256 bytes at most.
    pub package: String,
    /// The package that this path of the running system belongs to, instead of `package`.
    pub store_path: Option<String>,
}

/// The release that a package shall keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pin {
    Release(String),
    /// The one that is installed now. For an AI tool.
    Installed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyChange {
    pub package: String,
    pub source: String,
    pub pin: Option<Pin>,
    /// What was on the screen, see [`PackagePolicy`](crate::software::PackagePolicy::revision).
    pub expected_revision: u64,
}

/// What root can be asked to do. There is nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    CheckSystem,
    CheckAiTools,
    CheckApplications,
    CheckPackages,
    /// Puts an interrupted change right.
    Recover,
    /// Builds and installs this [`Plan`](crate::pending::Plan), and nothing else.
    Update {
        plan: String,
        /// Root finds out by itself what the computer runs on. This only says whether the
        /// person knows.
        warning: PowerWarning,
    },
    /// Starts the computer again, when what is installed needs it.
    Reboot,
}

/// Who has begun what a person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BegunBy {
    /// It has looked at everything again.
    Root,
    /// The session manager of the computer. That is so for [`Action::Reboot`] after an
    /// installation that changed the api, when root's programs are from another build and
    /// could not be asked. What root looks at before it was looked at all the same.
    Logind,
}

/// What the person clicked on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenParams {
    /// `None`: the next update.
    pub run_id: Option<String>,
    pub activation_token: Option<String>,
}
