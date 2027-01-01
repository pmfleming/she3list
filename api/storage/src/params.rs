//! What the methods take. [`SetPolicy`](crate::storage::SetPolicy) takes a whole
//! [`Policy`](crate::model::Policy).
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// No more owners than an inventory can have candidates.
pub const MOST_OWNERS: usize = 8192;

/// What a person has looked at and wants removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanParams {
    /// The `revision` of the inventory that the person saw.
    pub revision: String,
    /// The `project` of candidates, from 1 to [`MOST_OWNERS`]. Only what these have is
    /// touched: what is eligible, the agent sessions named here, and removals that stopped in
    /// the middle. `None` is everyone, but no agent session.
    pub owners: Option<Vec<PathBuf>>,
}

impl CleanParams {
    /// Everything that is eligible in this inventory.
    #[must_use]
    pub fn all(revision: impl Into<String>) -> Self {
        Self {
            revision: revision.into(),
            owners: None,
        }
    }
}
