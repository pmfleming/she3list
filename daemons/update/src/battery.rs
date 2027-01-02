//! Whether the battery is low, and the end of a build when it becomes that.
//!
//! "Low" is what the system calls low: the warning level that UPower gives to all batteries
//! together. Root asks UPower itself. While a build runs, its own process listens, so that
//! nothing has to find the build in order to stop it.
use crate::{building, config::Config, process::Runner};
use anyhow::{Context, Result};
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
/// For one answer of UPower.
const PATIENCE: Duration = Duration::from_secs(1);
/// UPower tells each change. This is for when it was started again or was not there.
const AGAIN: Duration = Duration::from_secs(60);

pub async fn level(config: &Config) -> Battery {
    let asked = timeout(PATIENCE, async {
        let connection = connect(config).await?;
        read(&properties(&connection).await?).await
    });
    let read = asked.await.context("UPower says nothing in time").flatten();
    read.unwrap_or_else(|error| {
        tracing::debug!(error = format!("{error:#}"), "the battery is not known");
        Battery::Unknown
    })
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
async fn low(config: &Config, runner: &Runner) {
    loop {
        if let Err(error) = watch(config, runner).await {
            tracing::debug!(error = format!("{error:#}"), "the battery is not known");
            sleep(AGAIN).await;
            continue;
        }
        return;
    }
}

async fn watch(config: &Config, runner: &Runner) -> Result<()> {
    let connecting = async {
        let connection = connect(config).await?;
        let properties = properties(&connection).await?;
        // From here on no change is missed, and then it is read for the first time.
        let changes = properties.receive_properties_changed().await?;
        anyhow::Ok((properties, changes))
    };
    let connecting = timeout(PATIENCE, connecting).await;
    let (properties, mut changes) = connecting.context("UPower says nothing in time")??;
    loop {
        let level = timeout(PATIENCE, read(&properties)).await;
        // UPower says "low" only of a battery that is being used. What systemd says counts
        // too, as it does where a build is begun.
        if level.context("UPower says nothing in time")?? == Battery::Low
            && building::power(runner).await != Power::Mains
        {
            return Ok(());
        }
        tokio::select! {
            change = changes.next() => drop(change.context("The bus is gone")?),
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
    Ok(meaning(u32::try_from(level)?))
}

/// The numbers of UPower: 1 is none, 2 is "discharging" and only for a UPS, and then low,
/// critical, and so low that the computer is about to turn itself off.
fn meaning(level: u32) -> Battery {
    match level {
        1 | 2 => Battery::Enough,
        3..=5 => Battery::Low,
        _ => Battery::Unknown,
    }
}
