//! The storage daemon as a library: [`run`] is the whole daemon, [`report::scan`] the one
//! command that talks to it, and `main.rs` the program around them.
//!
//! What deletes is not part of the library, and neither is what reads or writes the state.
//! Both need the owner of the state, which only a daemon that holds its folder has:
//!
//! ```compile_fail,E0603
//! use storage_daemon::clean::Cleanup;
//! ```
//!
//! ```compile_fail,E0603
//! use storage_daemon::state::save_policy;
//! ```
mod advise;
mod api;
mod caches;
mod clean;
mod course;
mod daemon;
mod ending;
pub mod model;
pub mod report;
mod scan;
mod service;
#[expect(
    clippy::disallowed_methods,
    reason = "Nix writes the configuration as JSON, and the state is in files of JSON until it is in the store (job 12)"
)]
mod state;
mod tend;
mod tree;
mod units;

pub use daemon::run;
pub use state::load_config;
