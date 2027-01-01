use std::{
    env,
    path::{Path, PathBuf},
};

use crate::logging::Logs;
use shelllist_daemon_core::{XdgRoot, resolve_xdg_path, resolve_xdg_root};

const FOLDER: &str = "nm-daemon";

/// Where the daemon keeps things, and for whom it works.
///
/// The session and the machine are not here: which buses and `PATH`, where `nmcli` is found,
/// are the same for every daemon of a session, and are read from the environment where they
/// are used.
#[derive(Debug, Clone)]
pub struct Config {
    /// Holds the socket. Without it the daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// Remembers the sign-in pages that were opened. Without it none is opened.
    pub portal_ledger: Option<PathBuf>,
    /// Holds the last list of networks and what is known of their connections, until the
    /// next boot.
    pub cache_dir: PathBuf,
    /// Holds the history of connects and forgotten profiles, and the log database.
    pub state_dir: PathBuf,
    /// Who may use a private profile. Without a name there can be none.
    pub user: Option<String>,
    /// A text file for the log, instead of the database.
    pub log_file: Option<PathBuf>,
    /// The log that `daemon.logs` reads: of the [`LogGuard`](crate::logging::LogGuard) of this
    /// process, whoever set up its logging. The environment does not have it.
    pub logs: Option<Logs>,
}

impl Config {
    pub fn from_environment() -> Self {
        let runtime_dir = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let cache_dir = match &runtime_dir {
            Some(folder) => folder.join(FOLDER),
            None => {
                let user = rustix::process::geteuid().as_raw();
                env::temp_dir().join(format!("{FOLDER}-{user}"))
            }
        };
        Self {
            portal_ledger: resolve_xdg_path(
                XdgRoot::Runtime,
                "nm-daemon-portal",
                Path::new("portal.json"),
            ),
            state_dir: resolve_xdg_root(XdgRoot::State)
                .map_or_else(|| cache_dir.clone(), |root| root.join(FOLDER)),
            user: ["USER", "LOGNAME"]
                .into_iter()
                .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty())),
            log_file: env::var_os("NM_DAEMON_LOG_FILE").map(PathBuf::from),
            logs: None,
            runtime_dir,
            cache_dir,
        }
    }

    pub(crate) fn log_database(&self) -> PathBuf {
        self.state_dir.join("logs-turso-v1.db")
    }

    /// For the commands, and for a daemon whose database cannot be used.
    pub(crate) fn default_log_file(&self) -> PathBuf {
        self.cache_dir.join("nm-daemon.log")
    }
}
