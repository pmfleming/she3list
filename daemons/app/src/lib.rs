//! The app daemon as a library: [`run`] is the whole daemon, `main.rs` the program around it.
pub mod api;
mod autostart;
#[cfg(feature = "benchmarks")]
pub mod benchmarks;
pub mod catalog;
mod config;
pub mod daemon;
pub mod history;
#[expect(
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
pub mod hyprland;
pub mod launch;
mod metrics;
pub mod model;
mod ownership;
mod persistence;
mod platform;
mod process;
mod rates;
pub mod resources;
pub mod service;
pub mod settings;
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "what the update worker prints is JSON, until its daemon has left that (job 10)"
)]
pub mod software;

pub use config::Config;
pub use daemon::run;
pub use persistence::registrations;
