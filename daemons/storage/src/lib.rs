//! The storage daemon as a library: [`run`] is the whole daemon, [`report::scan`] the one
//! command that talks to it, and `main.rs` the program around them.
mod advise;
mod api;
mod caches;
pub mod clean;
mod daemon;
pub mod model;
pub mod report;
pub mod scan;
mod service;
#[expect(
    clippy::disallowed_methods,
    reason = "Nix writes the configuration as JSON, and the state is in files of JSON until it is in the store (job 12)"
)]
pub mod state;
mod tend;
mod tree;
mod units;

pub use daemon::run;
