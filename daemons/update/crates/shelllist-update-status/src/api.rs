//! Update-owned read API. These requests cannot authorize privileged effects.
use serde::{Deserialize, Serialize};

pub const API_VERSION: u32 = 1;
pub const CHANGED: &str = "updates.changed";
pub const METHODS: &[&str] = &[
    "updates.refresh",
    "updates.getOverview",
    "updates.queryHistory",
    "updates.readLog",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryQuery {
    pub query: String,
    pub cursor: Option<String>,
    pub run_id: Option<String>,
    pub limit: Option<usize>,
    pub lane: Option<String>,
    pub outcome: Option<String>,
    pub anchor_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogQuery {
    pub run_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyQuery {}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateState {
    pub available: bool,
    pub ready: bool,
    pub lanes: Vec<UpdateLane>,
    pub jobs: Vec<UpdateJob>,
    pub state_directory: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateJob {
    pub name: String,
    pub operation: String,
    pub status: String,
    pub phase: String,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateLane {
    pub name: String,
    pub ready: bool,
    pub revision: Option<String>,
    pub base_hash: Option<String>,
    pub created_at: Option<u64>,
    pub auto_apply: bool,
    pub system: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{EmptyQuery, HistoryQuery, LogQuery};

    #[test]
    fn read_requests_reject_effects_and_unknown_fields() {
        assert!(serde_json::from_str::<HistoryQuery>(r#"{"command":"apply"}"#).is_err());
        assert!(serde_json::from_str::<EmptyQuery>(r#"{"install":true}"#).is_err());
        assert!(
            serde_json::from_str::<LogQuery>(r#"{"run_id":"run-1","path":"/etc/shadow"}"#).is_err()
        );
        assert!(serde_json::from_str::<HistoryQuery>("{}").is_ok());
    }
}
