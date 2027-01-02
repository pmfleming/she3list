//! Whether the battery is low, and the end of a build when it becomes that.
//!
//! "Low" is what the system calls low: the warning level that UPower gives to all batteries
//! together. Root asks UPower itself. While a build runs, its own process listens, so that
//! nothing has to find the build in order to stop it.
use crate::{building, config::Config, process::Runner};
use anyhow::{Context, Result, bail};
use futures_util::StreamExt as _;
use std::time::Duration;
use tokio::time::{sleep, timeout};
use update_api::building::{Battery, Power};
use zbus::{fdo::PropertiesProxy, names::InterfaceName};

const UPOWER: &str = "org.freedesktop.UPower";
/// All batteries together.
const DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const INTERFACE: &str = "org.freedesktop.UPower.Device";
const LEVEL: &str = "WarningLevel";
const SILENT: &str = "UPower does not answer";
/// For one answer of UPower.
const PATIENCE: Duration = Duration::from_secs(1);
/// UPower tells each change. This is for when it was started again or was not there.
pub const AGAIN: Duration = Duration::from_secs(60);

/// An error where UPower does not say it.
pub async fn level(config: &Config) -> Result<Battery> {
    let asked = timeout(PATIENCE, async {
        let connection = connect(config).await?;
        read(&properties(&connection).await?).await
    });
    asked.await.context(SILENT)?.context(SILENT)
}

/// Waits until UPower says something, and no longer than [`AGAIN`].
pub async fn answers(config: &Config) {
    let asking = async {
        let connection = connect(config).await?;
        let properties = properties(&connection).await?;
        // From here on it is not missed when it comes.
        let mut owners = properties.inner().receive_owner_changed().await?;
        while !matches!(timeout(PATIENCE, read(&properties)).await, Ok(Ok(_))) {
            owners.next().await.context("The bus is gone")?;
        }
        anyhow::Ok(())
    };
    tokio::select! {
        Ok(()) = asking => {}
        () = sleep(AGAIN) => {}
    }
}

/// Does `work`, and interrupts it when the battery becomes low while the computer runs on it.
/// Only what ends well when it is interrupted belongs in here: a build, and no installation.
pub async fn while_it_lasts<T>(
    config: &Config,
    runner: &Runner,
    work: impl AsyncFnOnce(&Runner) -> Result<T>,
) -> Result<T> {
    let runner = runner.for_a_build();
    let work = work(&runner);
    tokio::pin!(work);
    tokio::select! {
        biased;
        done = &mut work => return done,
        () = low(config, &runner) => {}
    }
    eprintln!("The battery is low; the build is stopped");
    runner.stop_for_battery();
    work.await
}

/// Ready when the computer runs on its battery and that is low.
///
/// Where UPower says nothing the build goes on. That is no reason to begin one, but nobody
/// says either that the battery is low, and only that ends what is being built.
async fn low(config: &Config, runner: &Runner) {
    while let Err(error) = watch(config, runner).await {
        building::tell(Some(&error));
        answers(config).await;
    }
}

async fn watch(config: &Config, runner: &Runner) -> Result<()> {
    let connecting = async {
        let connection = connect(config).await?;
        let properties = properties(&connection).await?;
        // From here on no change is missed, and then it is read for the first time.
        let changes = properties.receive_properties_changed().await?;
        let owners = properties.inner().receive_owner_changed().await?;
        anyhow::Ok((properties, changes, owners))
    };
    let connecting = timeout(PATIENCE, connecting).await;
    let (properties, mut changes, mut owners) = connecting.context(SILENT)?.context(SILENT)?;
    loop {
        let level = timeout(PATIENCE, read(&properties)).await;
        let level = level.context(SILENT)?.context(SILENT)?;
        building::tell(None);
        // UPower says "low" only of a battery that is being used. What systemd says counts
        // too, as it does where a build is begun.
        if level == Battery::Low && !matches!(building::power(runner).await, Ok(Power::Mains)) {
            return Ok(());
        }
        tokio::select! {
            change = changes.next() => drop(change.context("The bus is gone")?),
            owner = owners.next() => drop(owner.context("The bus is gone")?),
            () = sleep(AGAIN) => {}
        }
    }
}

async fn connect(config: &Config) -> zbus::Result<zbus::Connection> {
    let connection = match &config.system_bus {
        Some(address) => zbus::connection::Builder::address(address.as_str()),
        None => zbus::connection::Builder::system(),
    };
    connection.build().await
}

async fn properties(connection: &zbus::Connection) -> zbus::Result<PropertiesProxy<'static>> {
    let properties = PropertiesProxy::builder(connection);
    properties.destination(UPOWER).path(DEVICE).build().await
}

async fn read(properties: &PropertiesProxy<'_>) -> Result<Battery> {
    let interface = InterfaceName::from_static_str_unchecked(INTERFACE);
    let level = properties.get(interface, LEVEL).await?;
    meaning(u32::try_from(level)?)
}

/// The numbers of UPower: 1 is none, 2 is "discharging" and only for a UPS, and then low,
/// critical, and so low that the computer is about to turn itself off.
fn meaning(level: u32) -> Result<Battery> {
    match level {
        1 | 2 => Ok(Battery::Enough),
        3..=5 => Ok(Battery::Low),
        // 0 is UPower's own word for "unknown".
        other => bail!("UPower does not know how the battery is ({other})"),
    }
}
