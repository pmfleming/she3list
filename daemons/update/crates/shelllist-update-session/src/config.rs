use std::path::PathBuf;

use shelllist_daemon_core::{XdgRoot, resolve_xdg_root};
use shelllist_update_store::public::Ledger;

/// Where the daemon finds things, and what it runs.
#[derive(Debug, Clone)]
pub struct Config {
    /// Holds the socket. Without it the daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// What root writes down about its runs.
    pub state_dir: PathBuf,
    /// What the rebuild scripts of this person write down. `None`: nobody knows where.
    pub rebuild_dir: Option<PathBuf>,
    /// Reads for this daemon. An absolute path, and never one that a caller names.
    pub worker: PathBuf,
    /// Shows the updates when somebody clicks on a notification.
    pub shelllist: PathBuf,
    /// Remembers which outcomes were told. `None`: nobody is told of any.
    pub deliveries: Option<PathBuf>,
    pub system: System,
}

/// What is outside the session: the sockets of root, and the bus of the system.
#[derive(Debug, Clone)]
pub struct System {
    pub actions: PathBuf,
    pub policy: PathBuf,
    /// Where root tells what it has written down. `None`: at its own socket, for the folder
    /// of the system, and for any other folder the file is read.
    pub observations: Option<PathBuf>,
    /// Whoever listens at them has to be this one. Only a test names another than root.
    pub owner: u32,
    /// The address of the bus with the session manager. `None`: the system bus.
    pub bus: Option<String>,
}

impl Default for System {
    fn default() -> Self {
        Self {
            actions: "/run/nixos-update-actions.sock".into(),
            policy: "/run/nixos-package-policy.sock".into(),
            observations: None,
            owner: 0,
            bus: None,
        }
    }
}

impl Config {
    /// What root writes down, and how this daemon reads it.
    pub(crate) fn ledger(&self) -> Ledger {
        match &self.system.observations {
            Some(socket) => Ledger::asked_at(&self.state_dir, socket, self.system.owner),
            None => Ledger::of(&self.state_dir),
        }
    }

    pub fn from_environment() -> Self {
        let path = |name| std::env::var_os(name).map(PathBuf::from);
        let or = |name, usual: &str| path(name).unwrap_or_else(|| usual.into());
        let state = resolve_xdg_root(XdgRoot::State);
        // They are beside the notifications of `bar`, where they always were.
        let notifications = path("BAR_DAEMON_NOTIFICATION_DATABASE")
            .or_else(|| Some(state.as_ref()?.join("bar-daemon/notifications.sqlite3")));
        let told = std::env::var_os("BAR_DAEMON_UPDATE_DESKTOP").is_none_or(|it| it != "0");
        Self {
            runtime_dir: path("XDG_RUNTIME_DIR"),
            state_dir: or(
                "BAR_DAEMON_UPDATE_STATE_DIR",
                "/var/lib/nixos-delayed-updates-v2",
            ),
            rebuild_dir: path("BAR_DAEMON_REBUILD_STATE_DIR")
                .or_else(|| Some(state?.join("nixos-rebuild"))),
            worker: or(
                "BAR_DAEMON_UPDATE_WORKER",
                "/run/current-system/sw/bin/update-worker",
            ),
            shelllist: or("BAR_DAEMON_SHELLLIST", "shelllist"),
            deliveries: notifications
                .filter(|_| told)
                .map(|it| it.with_file_name("update-session-turso-v1.db")),
            system: System::default(),
        }
    }
}
