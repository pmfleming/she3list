use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Generation {
    pub id: u64,
    pub system: String,
    pub created_at: Option<u64>,
    pub active: bool,
    pub booted: bool,
    pub next_boot: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub generation: Option<u64>,
    #[serde(default)]
    pub page: String,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub query: String,
    pub revision: Option<String>,
}
