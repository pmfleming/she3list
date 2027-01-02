//! What the daemon says to systemd, and that nothing it starts can say it in its place. Systemd
//! is a socket of the test.
use std::time::Duration;

use anyhow::{Result, ensure};
use shelllist_daemon_core::api::Call as _;
use tokio::{
    net::UnixDatagram,
    time::{Instant, timeout},
};
use update_api::session::Generations;

use super::support::{Place, Session, until};

/// The daemon as a unit with `NotifyAccess=` starts it.
async fn start() -> Result<(Session, UnixDatagram)> {
    let place = Place::new()?;
    let address = place.path("run/notify");
    let systemd = UnixDatagram::bind(&address)?;
    let session = Session::start_with(place, |command| {
        command.env("NOTIFY_SOCKET", &address);
    })
    .await?;
    Ok((session, systemd))
}

#[tokio::test]
async fn a_worker_cannot_speak_to_systemd_for_the_daemon() -> Result<()> {
    let (mut session, systemd) = start().await?;
    session.place.order("silent")?;
    let mut peer = session.peer().await?;
    let _asked = peer.ask::<Generations>(&Generations::example()).await?;
    until("the worker", || !session.place.started().is_empty()).await?;
    let worker = session.place.started()[0];
    let environment = std::fs::read(format!("/proc/{worker}/environ"))?;
    let given = String::from_utf8_lossy(&environment);
    assert!(given.contains("XDG_RUNTIME_DIR="), "{given}");
    assert!(!given.contains("NOTIFY_SOCKET"), "{given}");
    let told = systemd.try_recv(&mut [0; 64]);
    assert!(told.is_err(), "it was told before a minute was over");
    session.shutdown().await
}

/// The next failure then counts as the first, and systemd waits 2 seconds again.
#[tokio::test]
#[ignore = "lasts more than a minute"]
async fn a_healthy_minute_is_told_once() -> Result<()> {
    let (mut session, systemd) = start().await?;
    let begun = Instant::now();
    let mut told = [0; 64];
    let length = timeout(Duration::from_secs(90), systemd.recv(&mut told)).await??;
    assert_eq!(&told[..length], b"RESTART_RESET=1");
    let after = begun.elapsed();
    ensure!(after > Duration::from_secs(55), "after {after:?}");
    let again = timeout(Duration::from_secs(5), systemd.recv(&mut told)).await;
    assert!(again.is_err(), "told twice");
    session.shutdown().await
}
