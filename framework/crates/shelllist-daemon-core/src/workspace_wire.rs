//! The words of the workspaces, which two daemons and the store of one have in common. Policy
//! remains in the owning daemon.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const MAX_WORKSPACE_ID: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchTarget {
    #[default]
    Default,
    Current,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub session: String,
    pub monitor: String,
    pub workspace_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    LandingPad,
    Launch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub request_id: String,
    pub context: Context,
    pub purpose: Purpose,
    /// None allocates a fresh ID; Some leases an existing destination.
    pub workspace_id: Option<i64>,
    pub origin: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub session: String,
    pub request_id: String,
    pub workspace_id: i64,
    pub generation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowIdentity {
    pub address: String,
    pub pid: u32,
    pub workspace_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub lease: Lease,
    pub window: WindowIdentity,
    pub follow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Close {
    pub request_id: String,
    pub context: Context,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub session: String,
    pub request_id: String,
}

/// Keys are never interpreted as paths or compositor code.
pub fn valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::valid_request_id;

    #[test]
    fn the_name_of_a_request_is_no_path_and_no_code() {
        for invalid in ["", "../other", "x;y", "x\n", "é"] {
            assert!(!valid_request_id(invalid));
        }
        assert!(valid_request_id("app-operation_123"));
    }
}
