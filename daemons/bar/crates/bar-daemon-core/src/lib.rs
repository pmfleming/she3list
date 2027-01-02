#![recursion_limit = "256"]

//! Session integration, policy, and action service for a Quickshell desktop bar.
//!
//! The modules are private: what a program gets from here is how to start a daemon or a
//! command. What the daemons say to their callers is in `bar-api`.

use std::time::Duration;

use anyhow::Context as _;
use bar_api::power::sleep::{Idle, IdleRequest};
use shelllist_daemon_core::BlockingCaller;

mod activity;
mod agenda_maintenance;
mod audio;
mod battery;
mod brightness;
mod bus;
pub mod component;
mod compositor;
mod daemon;
mod desktop_identity;
mod display_policy;
mod hyprland;
use bar_location_api as location_place;
mod media;
mod model;
mod osd_hardware;
#[expect(
    clippy::disallowed_methods,
    reason = "the files of the policies and settings, which only these daemons read, are JSON until they are in the store (job 12)"
)]
mod paths;
mod power;
mod presentation;

mod session_sleep;
mod sleep;
mod sleep_policy;
mod state;
mod stream;
mod text;
mod theme;
mod time;
#[expect(
    clippy::disallowed_methods,
    reason = "the location service on the system bus and its public file say everything as JSON"
)]
mod timezone;
mod timezone_regions;
mod updates;
mod work_area;
mod workspace;

#[cfg(test)]
mod test_support;

pub use agenda_maintenance::AgendaMaintenance;
pub use workspace::{CommandKind as WorkspaceCommand, run_command as run_workspace_command};

/// Transfers an explicit private Agenda store offline; never controls services.
pub async fn run_agenda_maintenance(command: AgendaMaintenance) -> anyhow::Result<()> {
    command.run().await
}

/// Runs `bar-daemon` until it receives a termination signal.
pub async fn run_daemon(native: bar_native_api::NativeProviders) -> anyhow::Result<()> {
    daemon::status::run(native).await
}

/// Generates the selected sleep profile and replaces this process with hypridle.
pub async fn run_idle(config: &std::path::Path, hypridle: &std::path::Path) -> anyhow::Result<()> {
    sleep_policy::run(config, hypridle).await
}

const CONNECTS: Duration = Duration::from_secs(5);
/// Longer than the daemon takes, which waits for the lock of the session and for its helper.
const ANSWERS: Duration = Duration::from_secs(100);

/// Requests the current idle policy through the resident service.
pub async fn run_idle_sleep(
    sleep_minutes: u32,
    generation: &str,
    episode: u64,
) -> anyhow::Result<()> {
    let request = IdleRequest {
        sleep_minutes,
        generation: generation.into(),
        episode,
    };
    let socket = paths::socket::<bar_api::PowerDaemon>()?;
    let asked = tokio::task::spawn_blocking(move || {
        let mut daemon = BlockingCaller::connect(bar_api::PowerDaemon, &socket, CONNECTS)?;
        anyhow::Ok(daemon.call::<Idle>(&request, ANSWERS)?)
    });
    asked.await?.context("automatic sleep failed")?;
    Ok(())
}

/// Reports read-only kernel, swap and Lenovo/ThinkPad sleep diagnostics, a line for each.
pub fn sleep_diagnostics() -> String {
    sleep::diagnostics::report(&sleep::diagnostics::system())
}

/// Whether the compositor says that the session is locked. It changes nothing.
pub async fn inspect_lock() -> anyhow::Result<bool> {
    sleep::inspect_lock().await
}

/// Run the power owner with a statically selected policy assembly.
pub async fn run_power_daemon(native: bar_native_api::NativeProviders) -> anyhow::Result<()> {
    daemon::power::run(native).await
}
/// Run the compositor owner without unrelated native providers.
pub async fn run_compositor_daemon(native: bar_native_api::NativeProviders) -> anyhow::Result<()> {
    daemon::compositor::run(native).await
}
/// Run the activity owner without unrelated native providers.
pub async fn run_activity_daemon(native: bar_native_api::NativeProviders) -> anyhow::Result<()> {
    daemon::activity::run(native).await
}
/// Run the notification owner with its native sharing provider.
pub async fn run_notification_daemon(
    native: bar_native_api::NativeProviders,
) -> anyhow::Result<()> {
    daemon::notifications::run(native).await
}

/// Pure native-provider interfaces consumed by the owner libraries.
pub use bar_native_api::NativeProviders;
