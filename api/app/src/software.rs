//! The software catalog: what is installed, by which package, and which release exists.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Release {
    pub version: Option<String>,
    pub source: String,
    pub checked_at: Option<u64>,
    pub attempted_at: Option<u64>,
    pub stale: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Installation {
    pub stale: bool,
    pub scope: String,
    pub package_name: String,
    pub store_path: Option<String>,
    pub declared_version: Option<String>,
    pub active_version: Option<String>,
    pub version_origin: String,
    pub release: Option<Release>,
    pub update_route: Option<UpdateRoute>,
    pub release_state: Option<ReleaseState>,
    pub channel: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateRoute {
    Nixos,
    Vendor,
    SelfUpdater,
    Local,
    #[default]
    Unknown,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseState {
    Current,
    Newer,
    Different,
    Cached,
    Failed,
    NotChecked,
    Local,
    #[default]
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub kind: String,
    pub category: String,
    pub installations: Vec<Installation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Snapshot {
    pub revision: u64,
    pub observed_at: u64,
    pub inventory_available: bool,
    pub inventory_total: usize,
    pub inventory_included: usize,
    pub error: Option<String>,
    pub entries: Vec<Record>,
}
