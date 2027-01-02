//! Process ownership and failure isolation on a private D-Bus and private runtime.
use anyhow::{Context, Result, ensure};
#[path = "session/activity.rs"]
mod activity;
#[path = "session/bar.rs"]
mod bar;
#[path = "session/compositor.rs"]
mod compositor;
#[path = "session/notifications.rs"]
mod notifications;
#[path = "session/power.rs"]
mod power;
mod support;
use bar_api::{
    activity::{self as agenda, ActivityDaemon, location::TimezoneChanged},
    compositor::{CompositorDaemon, Snapshot as WorkspaceSnapshot},
    notifications::NotificationDaemon,
    power::{PowerDaemon, Snapshot},
    status::{BarDaemon, Snapshot as StatusSnapshot},
};
use std::{path::Path, time::Duration};
use support::{Session, no};
use tokio::{process::Child, time::timeout};

fn assert_no_audio_controller(process: &Child) -> Result<()> {
    let pid = process.id().context("running process")?;
    for thread in std::fs::read_dir(format!("/proc/{pid}/task"))? {
        let name = std::fs::read_to_string(thread?.path().join("comm"))?;
        ensure!(
            !name.starts_with("bar-pipewire"),
            "foreign process started an audio controller: {name}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn notification_startup_failure_leaves_bar_available() -> Result<()> {
    let session = Session::new().await?;
    session
        .connection
        .request_name("org.freedesktop.Notifications")
        .await?;
    let mut failed = session.start(Path::new(env!("CARGO_BIN_EXE_notification-daemon")))?;
    ensure!(
        !timeout(Duration::from_secs(20), failed.wait())
            .await??
            .success()
    );
    let mut bar = session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))?;
    let mut panel = session.peer(BarDaemon).await?;
    panel.call::<StatusSnapshot>(&()).await?.map_err(no)?;
    ensure!(
        !session
            .root
            .path()
            .join("state/bar-daemon/notifications-turso-v2.db")
            .exists()
    );
    bar.kill().await?;
    Ok(())
}

#[tokio::test]
async fn power_remains_available_after_notification_owner_dies() -> Result<()> {
    let session = Session::new().await?;
    let mut notifications = session.start(Path::new(env!("CARGO_BIN_EXE_notification-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    session.peer(NotificationDaemon).await?;
    let mut panel = session.peer(PowerDaemon).await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_no_audio_controller(&power)?;
    ensure!(!session.root.path().join("state/bar-daemon/agenda").exists());
    notifications.kill().await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(
        power.try_wait()?.is_none(),
        "power stopped with notifications"
    );
    power.kill().await?;
    Ok(())
}

#[tokio::test]
async fn power_remains_available_after_the_compositor_daemon_dies() -> Result<()> {
    let session = Session::new().await?;
    let mut compositor = session.start(Path::new(env!("CARGO_BIN_EXE_compositor-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    let mut workspaces = session.peer(CompositorDaemon).await?;
    let mut panel = session.peer(PowerDaemon).await?;
    assert_no_audio_controller(&compositor)?;
    let state = workspaces.call::<WorkspaceSnapshot>(&()).await?;
    ensure!(!state.map_err(no)?.workspaces.available);
    compositor.kill().await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(power.try_wait()?.is_none());
    power.kill().await?;
    Ok(())
}

#[tokio::test]
async fn activity_restarts_without_resetting_power_or_bar() -> Result<()> {
    let session = Session::new().await?;
    activity::services::serve_timezone(&session).await?;
    let mut bar = session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    let mut status = session.peer(BarDaemon).await?;
    let first = status.call::<StatusSnapshot>(&()).await?.map_err(no)?;
    let mut panel = session.peer(PowerDaemon).await?;
    let before = panel.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_no_audio_controller(&power)?;
    ensure!(!session.root.path().join("state/bar-daemon/agenda").exists());
    let mut activity = session.start(Path::new(env!("CARGO_BIN_EXE_activity-daemon")))?;
    let mut calendar = session.peer(ActivityDaemon).await?;
    let mut zones = calendar.watch::<TimezoneChanged>(&()).await?;
    zones.until(|it| it.available).await?;
    let initial = calendar.call::<agenda::Snapshot>(&()).await?.map_err(no)?;
    assert_no_audio_controller(&activity)?;
    activity.kill().await?;
    let mut replacement = session.start(Path::new(env!("CARGO_BIN_EXE_activity-daemon")))?;
    let mut calendar = session.peer(ActivityDaemon).await?;
    let restarted = calendar.call::<agenda::Snapshot>(&()).await?.map_err(no)?;
    ensure!(restarted.activity.publication.epoch != initial.activity.publication.epoch);
    let after = panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(after.battery.publication.epoch == before.battery.publication.epoch);
    let last = status.call::<StatusSnapshot>(&()).await?.map_err(no)?;
    ensure!(last.media.publication.epoch == first.media.publication.epoch);
    ensure!(bar.try_wait()?.is_none() && power.try_wait()?.is_none());
    replacement.kill().await?;
    power.kill().await?;
    bar.kill().await?;
    Ok(())
}
