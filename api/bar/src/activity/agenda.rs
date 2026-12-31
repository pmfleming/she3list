//! The items of the agenda, which are events and to-dos.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogInfo {
    pub catalog_revision: u64,
    pub import_revision: u64,
    pub today: String,
    pub timezone: String,
}
