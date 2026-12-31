//! The clip daemon as a library: [`run`] is the whole daemon, `main.rs` the program around it.
mod actions;
mod config;
#[cfg(test)]
mod frontend_contract;
mod history_search;
mod owned;
mod wayland_io;
#[cfg(test)]
mod wayland_test_server;

pub mod api;
pub mod backend;
pub mod capture;
pub mod classification;
pub mod client;
pub mod daemon;
pub mod editor;
pub mod fake;
pub mod history;
pub mod history_store;
pub mod model;
pub mod selection;
pub mod session;
pub mod settings;
pub use config::Config;
pub use daemon::run;
