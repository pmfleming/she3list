//! The network daemon as a library: [`run`] is the whole daemon, `main.rs` the program
//! around it, which is also a client of a running daemon ([`run_command`]).
//!
//! Three programs beside it stay processes of their own: `nm-cast-policy`, which runs as
//! root with the right to change the firewall; `nm-credential-migrate`, which a person runs
//! once and which reads the keyring; and `nm-portal-launch`, which opens a browser and must
//! outlive the daemon. Nothing in this process has more rights than its user.
mod activation;
mod api;
mod application;
mod auth;
mod cache;
mod cast_policy;
pub mod cli;
mod command;
mod command_line;
mod config;
mod connect;
mod connect_cancel;
mod connect_error;
mod connect_wait;
mod credential_migration;
mod daemon;
mod daemon_band;
mod daemon_connect;
mod daemon_hotspot;
mod daemon_methods;
mod daemon_qr;
mod daemon_runtime;
mod daemon_scan;
mod daemon_secret;
mod daemon_statistics;
mod daemon_status;
mod daemon_vpn;
mod deadline;
mod diagnose;
mod discovery;
mod dns_probe;
mod error;
mod forget;
mod generated {
    include!(concat!(env!("OUT_DIR"), "/generated_config.rs"));
}
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "the fields of a record are one text in the log database, until the state is moved (job 12)"
)]
mod log_store;
#[expect(
    clippy::disallowed_types,
    reason = "the fields of a record are one text in the log database, until the state is moved (job 12)"
)]
pub mod logging;
mod logs_command;
mod model;
mod network_credentials;
mod networkmanager_compatibility;
mod nl80211;
mod nm;
mod portal;
mod qr;
mod random;
mod sync_dbus;
mod text;
mod variant;

#[cfg(test)]
mod test_support;

pub use cast_policy::run as run_cast_policy;
pub use command_line::{report_error, run_command};
pub use config::Config;
pub use credential_migration::{
    discard_legacy as discard_legacy_credential, run as credential_inventory,
};
pub use daemon::run;
