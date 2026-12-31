use std::path::PathBuf;

use shelllist_daemon_core::{XdgRoot, resolve_xdg_root};
use store::StoreConfig;

/// Where the daemon keeps things and what it runs.
///
/// The session itself is not here: which bus, which compositor, `PATH` and the folders
/// with desktop entries are the same for every daemon of a session, and are read from
/// the environment where they are used.
#[derive(Debug, Clone)]
pub struct Config {
    /// Holds the socket and the record of launches. Without it the daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// Without it there is no history of resource use, the catalog is composed in memory
    /// and its settings cannot be changed.
    pub store: Option<StoreConfig>,
    /// Asked for the installed software and its updates.
    pub update_worker: PathBuf,
}

impl Config {
    pub fn from_environment() -> Self {
        Self {
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(Into::into),
            // One directory for all daemons; each has a file of its own in it.
            store: resolve_xdg_root(XdgRoot::State)
                .map(|state| StoreConfig::new(state.join("she3list"))),
            update_worker: std::env::var_os("APP_DAEMON_UPDATE_WORKER").map_or_else(
                || "/run/current-system/sw/bin/update-worker".into(),
                Into::into,
            ),
        }
    }
}
