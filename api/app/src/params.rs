//! What the methods take.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::workspace_wire::LaunchTarget;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogParams {
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct QueryParams {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub generation: u64,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

const fn default_limit() -> usize {
    500
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ResourceHistoryParams {
    pub target_id: String,
    #[serde(default)]
    pub since_ms: Option<u64>,
    /// Freeze the selected window across pages and its statistical summary.
    #[serde(default)]
    pub until_ms: Option<u64>,
    /// Opaque cursor returned as `next_cursor` by the previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default = "default_history_limit")]
    pub limit: usize,
}

const fn default_history_limit() -> usize {
    1_000
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct EnergyOverviewParams {
    pub since_ms: u64,
    #[serde(default = "default_energy_limit")]
    pub limit: usize,
}

const fn default_energy_limit() -> usize {
    20
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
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
    pub const fn launches(self) -> bool {
        matches!(self, Self::Activate | Self::Launch | Self::DesktopAction)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Activate => "activate",
            Self::Launch => "launch",
            Self::FocusWindow => "focus-window",
            Self::Close => "close",
            Self::CloseWindow => "close-window",
            Self::MoveToWorkspace => "move-to-workspace",
            Self::DesktopAction => "desktop-action",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ExecuteParams {
    pub target_id: String,
    pub action: ApplicationAction,
    #[serde(default)]
    pub window_id: Option<String>,
    #[serde(default)]
    pub desktop_action_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub launch_target: LaunchTarget,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationStatusParams {
    pub operation_id: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct UpdateSettingsParams {
    pub target_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "category_patch"
    )]
    pub category: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_workspace: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autostart: Option<bool>,
}

fn category_patch<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}
