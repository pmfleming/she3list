use std::{env, path::PathBuf};

use anyhow::{Context, Result};
use shelllist_daemon_core::{XdgRoot, resolve_xdg_root};

use crate::RadioSwitch;

/// Where the daemon keeps things and what it takes on.
///
/// The machine and the session are not here: which system bus, which session bus and
/// which PipeWire are the same for every program of a session, and are read from the
/// environment by the libraries that connect to them. The daemon runs no programs.
///
/// The default has no folder at all, for tests of what needs none.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Holds the socket. Without it the daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// Holds the identities of devices, the policies and the Fast Pair keys. Without it
    /// the daemon does not start.
    pub state_dir: Option<PathBuf>,
    /// The Fast Pair models that whoever runs this machine trusts. Without it, or if
    /// there is no such file, there are none.
    pub fast_pair_models: Option<PathBuf>,
    /// Gets the files that other devices send. Without it they are refused.
    pub download_dir: Option<PathBuf>,
    /// Whether to ask callers about files that other devices send. Off, the daemon leaves
    /// them to another program.
    pub receives_files: bool,
    /// Off and on with all adapters at once, and on with one that is needed. Without it only
    /// BlueZ is asked.
    pub radio_switch: Option<RadioSwitch>,
}

impl Config {
    pub fn from_environment() -> Self {
        let path = |name: &str| env::var_os(name).map(PathBuf::from);
        Self {
            runtime_dir: path("XDG_RUNTIME_DIR"),
            state_dir: path("BT_DAEMON_STATE_DIR")
                .or_else(|| path("STATE_DIRECTORY"))
                .or_else(|| resolve_xdg_root(XdgRoot::State).map(|path| path.join("bt-daemon"))),
            fast_pair_models: path("BT_DAEMON_FAST_PAIR_METADATA")
                .or_else(|| Some("/etc/bluetooth/fast-pair-models.json".into())),
            download_dir: path("BT_DAEMON_DOWNLOAD_DIR")
                .or_else(|| path("XDG_DOWNLOAD_DIR"))
                .or_else(|| path("HOME").map(|home| home.join("Downloads"))),
            receives_files: env::var("BT_DAEMON_OBEX_INCOMING").is_ok_and(|value| value == "1"),
            // Who names a system bus has another BlueZ than that of this machine, and its
            // adapters are not behind the switch here. So no test can turn a radio off.
            radio_switch: env::var_os("DBUS_SYSTEM_BUS_ADDRESS")
                .is_none()
                .then(RadioSwitch::of_this_machine),
        }
    }

    pub(crate) fn state_file(&self, name: &str) -> Result<PathBuf> {
        let directory = self.state_dir.as_ref();
        directory
            .map(|directory| directory.join(name))
            .context("HOME is unavailable for state storage")
    }
}
