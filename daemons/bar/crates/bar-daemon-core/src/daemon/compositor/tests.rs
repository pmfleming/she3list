//! What belongs to a connection, over a socket in a folder of the test. Nothing here reaches a
//! compositor: that is in the tests of the whole process, where it is made up.
use std::os::unix::fs::PermissionsExt as _;

use anyhow::{Result, anyhow};
use tokio::time::timeout;

use super::{
    super::peer::{PATIENCE, Peer},
    *,
};

/// The work areas are only looked for while somebody watches them, whether that one stops or goes
/// away.
#[tokio::test]
async fn the_work_areas_are_looked_for_while_somebody_watches() -> Result<()> {
    let folder = tempfile::tempdir()?;
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))?;
    let listener = FrameListener::bind(folder.path(), api::CompositorDaemon::SOCKET).await?;
    let socket = listener.path().to_owned();
    let state = StateStore::default();
    let mut wanted = state.work_area_demand();
    let daemon = Arc::new(CompositorDaemon::new(state));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let limits = FrameLimits::default();
    let serving = tokio::spawn(listener.serve(daemon, limits, async {
        let _ = stopped.await;
    }));
    let mut reach = async |count| -> Result<()> {
        timeout(PATIENCE, wanted.wait_for(|it| *it == count)).await??;
        Ok(())
    };

    let mut panel = Peer::open(api::CompositorDaemon, &socket).await?;
    let mut other = Peer::open(api::CompositorDaemon, &socket).await?;
    let all = panel.call::<api::Snapshot>(&()).await?;
    let all = all.map_err(|refused| anyhow!("{refused:?}"))?;
    let mut preferences = panel.watch::<api::PreferencesChanged>(&()).await?;
    preferences.state().await?;
    reach(0).await?;

    let mut states = panel.watch::<api::WorkAreaChanged>(&()).await?;
    assert_eq!(states.state().await?, all.work_area);
    other.watch::<api::WorkAreaChanged>(&()).await?;
    reach(2).await?;
    panel.stop(states).await?;
    reach(1).await?;
    drop(other);
    reach(0).await?;
    let _ = stop.send(());
    serving.await?
}

/// A monitor that stops says so on its stream, and ends the daemon. That the session of the
/// compositor is over says more than the monitor that ended with it.
#[tokio::test]
async fn a_monitor_that_stops_ends_the_daemon() {
    let state = StateStore::default();
    let tasks = MonitorTasks::one_that_stops(state.clone());
    let error = timeout(PATIENCE, failed(&state, &tasks)).await.unwrap();
    assert!(error.to_string().contains("display-policy"), "{error}");
    let told = state.published::<displays::DisplaysChanged>().await.state;
    assert!(!told.available);
    assert!(told.error.unwrap().contains("display-policy"));

    state.compositor_failed(shelllist_hyprland::IpcError::SessionGone {
        configured: "old".into(),
        live: "new".into(),
    });
    let error = timeout(PATIENCE, failed(&state, &tasks)).await.unwrap();
    assert!(error.is::<shelllist_hyprland::IpcError>(), "{error}");
    tasks.shutdown().await;
}
