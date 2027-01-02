//! What the methods take.
use crate::kept::HistoryAnswer;
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::workspace_wire::LaunchTarget;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogParams {
    /// Ask the update daemon first, and wait for it.
    pub refresh: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryParams {
    pub query: String,
    /// One of the five categories, or empty for all.
    pub category: String,
    /// Comes back in the page.
    pub generation: u64,
    pub limit: usize,
}

/// Everything there is, as far as a list shows it.
impl Default for QueryParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            category: String::new(),
            generation: 0,
            limit: 500,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceHistoryParams {
    pub target_id: String,
    pub since_ms: Option<u64>,
    /// Keeps the window as it is for all pages and for the summary.
    pub until_ms: Option<u64>,
    /// `next_cursor` of the page before.
    pub cursor: Option<HistoryCursor>,
    /// From 1 to 10 000. What is outside counts as the nearer of the two.
    pub limit: usize,
}

impl ResourceHistoryParams {
    /// The first page of all that is kept of an application.
    #[must_use]
    pub fn of(target_id: impl Into<String>) -> Self {
        Self {
            target_id: target_id.into(),
            since_ms: None,
            until_ms: None,
            cursor: None,
            limit: 1_000,
        }
    }
}

/// Where a history goes on. Only the daemon reads it: give it back as it came.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryCursor {
    pub target_id: String,
    pub after_ms: u64,
    /// Another one as soon as something before the cursor was changed.
    pub epoch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnergyOverviewParams {
    pub since_ms: u64,
    pub limit: usize,
}

// The names are in the daemon's record of launches too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplicationAction {
    Activate,
    Launch,
    FocusWindow,
    Close,
    CloseWindow,
    MoveToWorkspace,
    DesktopAction,
}

impl ApplicationAction {
    /// Whether this action may start the application.
    #[must_use]
    pub const fn launches(self) -> bool {
        matches!(self, Self::Activate | Self::Launch | Self::DesktopAction)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecuteParams {
    pub target_id: String,
    pub action: ApplicationAction,
    /// For `FocusWindow`, `CloseWindow` and `MoveToWorkspace`.
    pub window_id: Option<String>,
    /// For `DesktopAction`.
    pub desktop_action_id: Option<String>,
    /// The `revision` of the row that the person saw. It is done only if that still holds.
    pub expected_revision: Option<u64>,
    pub workspace_id: Option<String>,
    pub launch_target: LaunchTarget,
    /// Chosen by the caller, so that the same request sent twice is done once: at most 118
    /// letters, digits, `-` and `_`.
    pub request_id: Option<String>,
}

impl ExecuteParams {
    /// An action with nothing more said about it.
    #[must_use]
    pub fn of(target_id: impl Into<String>, action: ApplicationAction) -> Self {
        Self {
            target_id: target_id.into(),
            action,
            window_id: None,
            desktop_action_id: None,
            expected_revision: None,
            workspace_id: None,
            launch_target: LaunchTarget::Default,
            request_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationParams {
    pub operation_id: String,
}

/// What is `None` stays as it is. `autostart` is changed alone.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateSettingsParams {
    pub target_id: String,
    /// `Some(None)`, or an empty name: none.
    pub category: Option<Option<String>>,
    pub new_workspace: Option<bool>,
    pub autostart: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerHistoryParams {
    /// [`HistoryQuestion::since_ms`](crate::kept::HistoryQuestion::since_ms) of the question
    /// that the person saw.
    pub question: i64,
    pub answer: HistoryAnswer,
}
