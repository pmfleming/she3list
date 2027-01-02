//! The programs that the daemon starts.
use std::ffi::OsStr;

use tokio::process::Command;

/// Where the daemon tells systemd how it is. A program that had it could say so in its place.
const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";

/// Every program of the daemon is started with this.
pub(crate) fn command(name: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(name);
    command.env_remove(NOTIFY_SOCKET);
    command
}
