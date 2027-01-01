//! The door of the daemon: its socket, and what goes on beside it.
use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use shelllist_daemon_core::api::Daemon as _;
use shelllist_daemon_tokio::frames::{FrameLimits, FrameListener};

use crate::{Config, NotificationService, api::UpdateDaemon, state::StateStore, updates};

shelllist_daemon_tokio::serve_tables! {
    service: UpdateDaemon;
    daemon: update_api::UpdateDaemon;
    tables: [update_api::session];
}

/// Runs until `stop` is ready, or until its socket cannot be had.
pub async fn run(
    config: Config,
    notifications: NotificationService,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let runtime_dir = config.runtime_dir.clone();
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the update socket")?;
    // First of all: a second daemon ends here, before it has told anybody anything.
    let listener = FrameListener::bind(&runtime_dir, update_api::UpdateDaemon::SOCKET).await?;
    let daemon = Arc::new(UpdateDaemon {
        config,
        state: StateStore::default(),
    });
    tracing::info!(socket = %listener.path().display(), "update-daemon started");
    let watched = Arc::clone(&daemon);
    let monitor = updates::monitor(&watched.state, &watched.config, notifications);
    tokio::select! {
        served = listener.serve(daemon, FrameLimits::default(), stop) => served,
        () = monitor => Ok(()),
    }
}
