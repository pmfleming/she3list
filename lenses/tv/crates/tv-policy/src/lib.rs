//! Pure decision logic of the Testing and Verification lens.
//!
//! Nothing here reads a file, a clock, a database or an environment variable,
//! and the crate has no dependencies. Every rule that decides whether an item
//! counts as proved lives here, so the rules can be given contracts later.
#![forbid(unsafe_code)]

pub mod category;
pub mod documents;
pub mod evidence;
pub mod fields;
pub mod gate;
pub mod hash;
pub mod lean;
pub mod tier;
pub mod verdict;

pub use category::{Category, TestKind, categorise};
pub use evidence::{
    ApprovalFact, Evidence, EvidenceState, Hashes, Record, Standing, TrustedModel, approved,
    axioms_are_standard, current_models, evidence_state, is_proved, required_evidence, standing,
    unapproved_models,
};
pub use gate::{Blocker, Rerun, RerunResult, item_blockers, unretired_removals};
pub use hash::{CodeHash, ContentHash, Digest, ParseHashError, StatementHash, ToolchainHash};
pub use tier::Tier;
pub use verdict::{Verdict, verdict};
