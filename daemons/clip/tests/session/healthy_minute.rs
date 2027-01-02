//! What the daemon says to systemd, which is a socket of the test. That nothing it starts has the
//! address is in every other test here: see `script` in `support`.
use anyhow::{Context as _, Result, ensure};
use tokio::{
    net::UnixDatagram,
    time::{Duration, Instant, timeout},
};

use crate::support::Session;

/// The next failure then counts as the first, and systemd waits 2 seconds again.
#[tokio::test]
#[ignore = "lasts more than a minute"]
async fn a_healthy_minute_is_told_once() -> Result<()> {
    let mut systemd = None;
    let mut session = Session::start_with(|root, _| {
        systemd = Some(UnixDatagram::bind(root.join("systemd")));
    })
    .await?;
    let systemd = systemd.context("it was not started")??;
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
