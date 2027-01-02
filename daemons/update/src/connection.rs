//! The one connection that the worker is started for.
//!
//! systemd accepts it and starts a worker for it, or a program of the session starts the
//! worker with one end of a pair. Either way it is the standard input.
use crate::{config::Config, process::Runner};
use anyhow::{Context, Result};
use shelllist_daemon_tokio::frames::FrameLimits;
use std::{os::fd::AsFd, time::Duration};
use tokio::net::UnixStream;

pub fn accepted() -> Result<UnixStream> {
    let descriptor = std::io::stdin().as_fd().try_clone_to_owned()?;
    let stream = std::os::unix::net::UnixStream::from(descriptor);
    stream
        .local_addr()
        .context("The standard input is not a connection")?;
    stream.set_nonblocking(true)?;
    Ok(UnixStream::from_std(stream)?)
}

/// What a program of root does for whoever asks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// It tells what was observed: the runs, the releases, when something is built. Every
    /// account of the computer may know that. The ledger that it reads is open to all of them
    /// too, and only its database engine cannot read it without writing beside it.
    Reads,
    /// It changes the system, or what was decided about it.
    Changes,
}

/// **Who may ask root.** All three of its programs ask here before they do anything.
///
/// The mode and the group of a socket are only the first door: there can be more people in
/// `wheel` than the one whose system it is. The user id is the one of whoever opened the
/// connection. Somebody who is handed an open connection asks in that name.
pub fn may_ask(config: &Config, door: Door, stream: &UnixStream) -> Result<bool> {
    let caller = stream.peer_cred().context("Nobody knows who asks")?.uid();
    Ok(match door {
        Door::Reads => true,
        Door::Changes => caller == 0 || caller == config.user()?.uid.as_raw(),
    })
}

/// The limits of a connection to root. When the unit is told to stop, a call that is under way
/// is answered in less time than systemd then waits before it kills: see `TimeoutStopSec`.
#[must_use]
pub fn limits(door: Door) -> FrameLimits {
    let closing = match door {
        Door::Reads => Duration::from_millis(700),
        // Two seconds are for a `systemctl` that does not end.
        Door::Changes => Duration::from_millis(2500),
    };
    FrameLimits {
        closing,
        ..FrameLimits::default()
    }
}

/// Ready when the program is told to end, so that whoever is connected hears it from us.
pub async fn told_to_end(runner: &Runner) {
    runner.interrupted().await;
}
