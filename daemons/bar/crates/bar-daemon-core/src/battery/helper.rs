//! Session-side helper client. The privileged service is an independent crate.
use anyhow::Result;
use bar_api::power::battery::NotChanged;
#[cfg(test)]
use bar_battery_helper::{BatteryHelper, ThresholdWriter};
pub(crate) use bar_battery_helper_api::{BUS_NAME, INTERFACE, OBJECT_PATH, ThresholdWriteResult};
use shelllist_daemon_tokio::frames::say;
#[cfg(test)]
use std::collections::HashMap;
use zbus::{Connection, connection};
#[cfg(test)]
const POLKIT_BUS: &str = "org.freedesktop.PolicyKit1";
#[cfg(test)]
const POLKIT_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
pub(crate) async fn set_thresholds(
    battery: &str,
    start: u8,
    end: u8,
) -> Result<ThresholdWriteResult> {
    let (actual_start_percent, actual_end_percent, verified): (u8, u8, bool) = write_call(
        battery,
        "SetThresholds",
        "SetThresholdsNonInteractive",
        &(battery, start, end),
    )
    .await?;
    Ok(ThresholdWriteResult {
        actual_start_percent,
        actual_end_percent,
        verified,
    })
}

pub(crate) async fn set_charge_behaviour(battery: &str, behaviour: &str) -> Result<String> {
    write_call(
        battery,
        "SetChargeBehaviour",
        "SetChargeBehaviourNonInteractive",
        &(battery, behaviour),
    )
    .await
}

async fn write_call<B, R>(
    battery: &str,
    interactive_method: &str,
    automatic_method: &str,
    body: &B,
) -> Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let cancellation = super::authorization::cancellation();
    if cancellation.as_ref().is_some_and(|value| *value.borrow()) {
        return Err(say(
            NotChanged::Cancelled,
            "battery operation cancelled before helper dispatch",
        ));
    }
    // Dedicated connection: closing it cancels only this authorization's owner,
    // never the shared fast-read/system connection or another operation.
    let budget = if cancellation.is_some() {
        super::authorization::HELPER_BUDGET
    } else {
        std::time::Duration::from_secs(5)
    };
    let connection = connection::Builder::system()
        .method_timeout(budget)
        .build()
        .await?;
    let method = if cancellation.is_some() {
        interactive_method
    } else {
        automatic_method
    };
    let result = dispatch_write(connection, method, body, cancellation).await;
    if let Err(error) = &result
        && super::authorization::is_unknown(error)
    {
        // Caller holds the effects lock. Persist before releasing it so the
        // monitor cannot automatically replay an uncertain start.
        let mut runtime = super::config::load_runtime().await.map_err(|failure| {
            anyhow::Error::from(super::authorization::OutcomeUnknown).context(failure)
        })?;
        if !runtime
            .authorization_uncertain_batteries
            .iter()
            .any(|id| id == battery)
        {
            runtime
                .authorization_uncertain_batteries
                .push(battery.into());
        }
        super::config::save_runtime(&runtime)
            .await
            .map_err(|failure| {
                anyhow::Error::from(super::authorization::OutcomeUnknown).context(failure)
            })?;
    }
    result
}

async fn dispatch_write<B, R>(
    connection: Connection,
    method: &str,
    body: &B,
    mut cancellation: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy = zbus::Proxy::new(&connection, BUS_NAME, OBJECT_PATH, INTERFACE).await?;
    let call = proxy.call(method, body);
    let result = if let Some(receiver) = cancellation.as_mut() {
        tokio::select! {
            biased;
            _ = super::authorization::cancelled(receiver) => None,
            result = call => Some(result),
        }
    } else {
        Some(call.await)
    };
    drop(proxy);
    // Explicit close, rather than relying on connection clone drop semantics.
    let _ = connection.close().await;
    match result {
        Some(Ok(value)) => Ok(value),
        // An fdo error name, such as AccessDenied, arrives as `Error::FDO`.
        Some(Err(zbus::Error::FDO(error)))
            if matches!(*error, zbus::fdo::Error::AccessDenied(_)) =>
        {
            let sentence = zbus::DBusError::description(&*error)
                .filter(|message| !message.is_empty())
                .unwrap_or("authorization denied")
                .to_owned();
            Err(say(NotChanged::NotAllowed, sentence))
        }
        Some(Err(error)) if nobody_has_it(&error) => Err(say(
            NotChanged::NoHelper,
            format!("the battery helper is not there: {error}"),
        )),
        // Failed replies can include partial writes; never imply rollback.
        _ => Err(super::authorization::OutcomeUnknown.into()),
    }
}

/// Whether the bus found nobody for the call, so that nothing was done. It says that before it
/// gives a call away, also when it could not start the program.
fn nobody_has_it(error: &zbus::Error) -> bool {
    let name = match error {
        zbus::Error::MethodError(name, ..) => name.to_string(),
        zbus::Error::FDO(error) => zbus::DBusError::name(&**error).to_string(),
        _ => return false,
    };
    let name = name.strip_prefix("org.freedesktop.DBus.Error.");
    name.is_some_and(|it| {
        ["ServiceUnknown", "NameHasNoOwner"].contains(&it) || it.starts_with("Spawn.")
    })
}

#[cfg(test)]
#[path = "authorization_tests.rs"]
pub(crate) mod authorization_tests;

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::ThresholdWriter;

    pub(super) fn writer(start: u8, end: u8) -> (TempDir, ThresholdWriter) {
        let directory = TempDir::new().unwrap();
        let battery = directory.path().join("BAT0");
        fs::create_dir(&battery).unwrap();
        fs::write(battery.join("type"), "Battery\n").unwrap();
        fs::write(
            battery.join("charge_control_start_threshold"),
            start.to_string(),
        )
        .unwrap();
        fs::write(
            battery.join("charge_behaviour"),
            "[auto] inhibit-charge force-discharge",
        )
        .unwrap();
        fs::write(
            battery.join("charge_control_end_threshold"),
            end.to_string(),
        )
        .unwrap();
        let root = directory.path().to_path_buf();
        (directory, ThresholdWriter::new(root))
    }

    #[tokio::test]
    async fn changed_thresholds_are_read_back_from_the_files() {
        let (_directory, writer) = writer(75, 80);
        assert_eq!(writer.get_charge_behaviour("BAT0").unwrap().0, "auto");
        assert!(writer.set_charge_behaviour("BAT0", "ship-mode").is_err());
        assert!(writer.set_thresholds("../../etc", 60, 80).is_err());
        assert!(writer.set_thresholds("BAT0", 80, 80).is_err());
        let result = writer.set_thresholds("BAT0", 60, 80).unwrap();
        // The caller learns what the files say now, not what it asked for.
        assert_eq!(
            (result.actual_start_percent, result.actual_end_percent),
            (60, 80)
        );
        assert!(result.verified);
        assert_eq!(writer.get_thresholds("BAT0").unwrap(), (60, 80));
    }
}
