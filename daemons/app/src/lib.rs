//! The app daemon as a library: [`run`] is the whole daemon, `main.rs` the program around it.
pub mod api;
mod autostart;
#[cfg(feature = "benchmarks")]
pub mod benchmarks;
pub mod catalog;
pub mod client;
mod config;
pub mod daemon;
#[cfg(test)]
mod frontend_contract;
pub mod history;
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
pub mod software;

pub use config::Config;
pub use daemon::run;
pub use persistence::registrations;
