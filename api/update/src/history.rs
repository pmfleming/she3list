//! The runs of the past 90 days, of the worker and of rebuilds by hand.
use crate::runs::{Outcome, RunRecord};
use serde::{Deserialize, Serialize};

/// Something that failed in a run, and the run that put it right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunIssue {
    /// Its place in [`RunRecord::components`]. `None`: the run itself.
    pub component: Option<u32>,
    pub failed_at: u64,
    pub recovered_at: Option<u64>,
    pub recovered_run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub record: RunRecord,
    pub outcome: Outcome,
    pub title: String,
    pub failed_stage: Option<String>,
    /// Of a rebuild by hand: whether the system is the new one.
    pub deployed: Option<bool>,
    pub issues: Vec<RunIssue>,
}

/// The newest run comes first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub available: bool,
    /// Names the history and the question.
    pub revision: String,
    /// How many there are on all pages.
    pub total: u32,
    /// So many of the first ones are needed to keep the runs that `anchor_ids` names.
    pub retain_through: u32,
    pub entries: Vec<HistoryEntry>,
    /// For the next page.
    pub cursor: Option<String>,
    pub error: Option<String>,
    /// As in [`UpdateState`](crate::overview::UpdateState::awaits_restart). The rebuilds by
    /// hand are here all the same, and the runs of the worker are not.
    pub awaits_restart: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunLog {
    pub run_id: String,
    pub text: String,
    /// There was more.
    pub truncated: bool,
}
