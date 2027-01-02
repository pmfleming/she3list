//! The restart of the computer, asked of its session manager.
//!
//! That is the way when root's programs cannot be asked because they are from another build,
//! which is so after an installation that changed the api, until the computer was started
//! again. Whoever sits at the computer may ask for this, as the power menu does, without a
//! password.
//!
//! What root looks at before a restart is not looked at here: whoever calls this has asked the
//! worker of the session for it (`reader::MayRestart`). An installation that begins in the
//! moment after that is not cut short: its unit has the time to end, and its journal puts it
//! right where it did not.
use anyhow::{Context, Result};
use shelllist_daemon_core::socket::{Refused, Unknown};
use std::time::Duration;
use update_api::refusals::NotStarted;

const PATIENCE: Duration = Duration::from_secs(3);

pub(crate) async fn reboot(bus: Option<&str>) -> Result<(), Refused<NotStarted>> {
    let asked = tokio::time::timeout(PATIENCE, ask(bus)).await;
    match asked {
        Ok(Ok(())) => Ok(()),
        // Another person is at the computer too, or a program blocks the restart.
        Ok(Err(error)) => {
            tracing::warn!(error = format!("{error:#}"), "the restart was not taken");
            Err(Refused::Said(NotStarted::NotTaken))
        }
        Err(_) => Err(Refused::Unknown(Unknown::Late)),
    }
}

async fn ask(bus: Option<&str>) -> Result<()> {
    let connection = match bus {
        Some(address) => zbus::connection::Builder::address(address).build().await,
        None => zbus::Connection::system().await,
    };
    let connection = connection.context("Connect to the system bus")?;
    let (name, path) = ("org.freedesktop.login1", "/org/freedesktop/login1");
    let manager = zbus::Proxy::new(&connection, name, path, "org.freedesktop.login1.Manager");
    // Nobody is asked for a password: where one would be needed, the answer is no.
    let interactive = false;
    let manager = manager.await.context("Find the session manager")?;
    manager
        .call::<_, _, ()>("Reboot", &(interactive,))
        .await
        .context("Ask for the restart")
}
