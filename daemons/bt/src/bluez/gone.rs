//! A device and its account key of Fast Pair go together, also when somebody else has BlueZ
//! remove the device, and also when nobody was there to see that.
//!
//! For this nothing is remembered but what is known anyway: which devices have a key, and what
//! BlueZ has. A device that has a key, and that BlueZ does not have although it has its adapter,
//! was removed. That is looked at whenever a device goes, whenever BlueZ is watched anew, and
//! whenever the keyring is open again.
use std::{collections::BTreeSet, time::Duration};

use anyhow::Result;

use super::{BluezBackend, snapshot::objects};
use crate::identity::KeyNote;

/// An adapter that is pulled out takes its devices along, and they go first.
const SETTLE: Duration = Duration::from_secs(1);
/// After a key could not be deleted.
const AGAIN: Duration = Duration::from_secs(60);

pub(super) async fn run(backend: &BluezBackend) {
    loop {
        backend.keyring.becomes(true).await;
        tokio::time::sleep(SETTLE).await;
        let deleted = delete_their_keys(backend).await;
        if let Err(error) = &deleted {
            tracing::warn!(error = %format!("{error:#}"), "a device is gone, and its key may still be in the keyring");
        }
        tokio::select! {
            () = backend.device_gone.notified() => {}
            () = backend.keyring.becomes(false) => {}
            () = tokio::time::sleep(AGAIN), if deleted.is_err() => {}
        }
    }
}

/// The first error counts, and the others are tried all the same.
async fn delete_their_keys(backend: &BluezBackend) -> Result<()> {
    let mut result = Ok(());
    for device_key in devices(backend).await? {
        if backend.identities.key_note(&device_key) != KeyNote::HasOne {
            continue;
        }
        let gate = crate::task::device_gate(&device_key);
        let _exclusive = gate.lock().await;
        // It may have come again in the meantime.
        if devices(backend).await?.contains(&device_key) {
            tracing::info!(%device_key, "a device was removed by somebody else; its key goes too");
            result = result.and(backend.keyring.forget(&device_key).await);
        }
    }
    backend.identities.flush().await?;
    result
}

/// Those that the daemon remembers and BlueZ does not have, although it has their adapter.
pub(super) async fn devices(backend: &BluezBackend) -> Result<BTreeSet<String>> {
    let objects = objects::fetch(&backend.system_bus).await?;
    let there = objects::all_devices(&objects)?;
    Ok(backend.identities.missing(&there))
}
