//! Notification integration owned by the Activity domain.
//!
//! The native server owns expiry, persistence, and signal delivery. SwayNC is
//! retained as an optional compatibility backend.

pub(crate) mod center;
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the clipboard daemon is asked with lines of JSON, until it has left that (job 6)"
)]
mod context_actions;
mod database;
mod decks;
pub(crate) mod engine;
pub(crate) mod history;
#[cfg(test)]
mod history_tests;
mod identity;
pub(crate) mod model;
pub(crate) mod persistence;
pub(crate) mod policy;
#[cfg(test)]
mod qualification_tests;
#[cfg(test)]
mod redesign_tests;
mod schema;
pub(crate) mod server;
pub(crate) mod service;
pub(crate) mod settings;
mod sharing;
mod storage;
#[expect(
    clippy::disallowed_methods,
    reason = "SwayNC says what changed as lines of JSON"
)]
mod swaync;
mod tickets;
mod timeline;

/// A number of notifications, of which the daemon never has so many.
pub(crate) fn count(of: usize) -> u32 {
    u32::try_from(of).unwrap_or(u32::MAX)
}

/// What the daemon does with the types of `bar-api`.
pub(crate) mod rules {
    pub(super) use super::sharing::SharingRules;
    pub(crate) use super::{
        center::CenterRules, history::HistoryRules, model::Record, policy::AppRules,
        settings::SettingsRules,
    };
}
