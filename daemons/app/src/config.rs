use std::path::{Path, PathBuf};

use shelllist_daemon_core::{XdgRoot, resolve_xdg_path};

/// Where the daemon keeps things and what it runs.
///
/// The session itself is not here: which bus, which compositor, `PATH` and the folders
/// with desktop entries are the same for every daemon of a session, and are read from
/// the environment where they are used.
#[derive(Debug, Clone)]
pub struct Config {
    /// Holds the socket and the record of launches. Without it the daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// Without it the catalog is composed in memory and its settings cannot be changed.
    pub software_catalog: Option<PathBuf>,
    /// Without it there is no history of resource use.
    pub resource_history: Option<PathBuf>,
    /// Asked for the installed software and its updates.
    pub update_worker: PathBuf,
}

impl Config {
    pub fn from_environment() -> Self {
        let state = |file| resolve_xdg_path(XdgRoot::State, "app-daemon", Path::new(file));
        Self {
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(Into::into),
            software_catalog: state("software-catalog-turso-v1.db"),
            resource_history: state("resource-history-turso-v1.db"),
            update_worker: std::env::var_os("APP_DAEMON_UPDATE_WORKER").map_or_else(
                || "/run/current-system/sw/bin/update-worker".into(),
                Into::into,
            ),
        }
    }
}
