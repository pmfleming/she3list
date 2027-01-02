//! A device goes with all that the daemon has of it, its account key of Fast Pair too: also when
//! somebody else has BlueZ remove the device, and also when nobody was there to see that.
//!
//! For this nothing is remembered but what is known anyway: which devices were paired, and what
//! BlueZ has. A device that was paired, and that BlueZ does not have although it has its adapter,
//! is taken as removed, but not at the first look: a list can be short for a moment, when BlueZ
//! or an adapter comes or goes. It has to be missing twice, some seconds apart, with the same
//! BlueZ and the same adapters. That is looked at whenever a device goes, whenever BlueZ is
//! watched anew, and whenever the keyring opens or closes. Nobody sees such a device any more,
//! and so nobody could ask for its removal.
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};

use anyhow::Result;
use bt_api::model::Keyring;

use super::{BluezBackend, snapshot::objects};
use crate::identity::KeyNote;

/// An adapter that is pulled out takes its devices along, and they go first.
const SETTLE: Duration = Duration::from_secs(1);
/// From one look to the next.
const BETWEEN: Duration = Duration::from_secs(5);
/// After a key could not be deleted, or BlueZ did not answer.
const AGAIN: Duration = Duration::from_secs(60);

/// What BlueZ did not have at one moment, and which BlueZ that was.
struct Look {
    /// The owner of its name on the bus.
    bluez: String,
    /// How often an adapter had come or gone by then.
    adapters: u64,
    /// Those that the daemon remembers and BlueZ does not have, although it has their adapter.
    missing: BTreeSet<String>,
}

impl Look {
    async fn at(backend: &BluezBackend) -> Result<Self> {
        // Before the question: what changes during it makes this look and the next one differ.
        let adapters = backend.adapter_changes.load(Ordering::Acquire);
        let (bluez, objects) = objects::ask(&backend.system_bus).await?;
        let there = objects::all_devices(&objects)?;
        Ok(Self {
            bluez,
            adapters,
            missing: backend.identities.missing(&there),
        })
    }

    /// Those that are missing in both looks. Two that were not taken under the same circumstances
    /// say nothing together.
    fn and(&self, next: &Self) -> BTreeSet<String> {
        if (&self.bluez, self.adapters) != (&next.bluez, next.adapters) {
            return BTreeSet::new();
        }
        &self.missing & &next.missing
    }
}

/// What became of devices that are gone.
enum Left {
    Nothing,
    /// It is not certain any more that they are gone.
    LookAgain,
    /// A key that could not be deleted, and its device with it.
    AKey,
}

pub(super) async fn run(backend: &BluezBackend) {
    let mut before: Option<Look> = None;
    loop {
        tokio::time::sleep(before.as_ref().map_or(SETTLE, |_| BETWEEN)).await;
        let open = backend.keyring.seen() == Keyring::Open;
        let again = match Look::at(backend).await {
            Ok(mut now) => {
                // The key of one that has one is waited for, and the keyring says when it opens.
                now.missing
                    .retain(|it| open || backend.identities.key_note(it) != KeyNote::HasOne);
                let gone = before.take().map(|it| it.and(&now)).unwrap_or_default();
                let left = forget_them(backend, &now, &gone).await;
                if matches!(left, Left::LookAgain) {
                    continue;
                }
                if now.missing.len() > gone.len() {
                    before = Some(now);
                    continue;
                }
                open && matches!(left, Left::AKey)
            }
            Err(error) => {
                // Nothing is known of any device then, and whoever lists them says it.
                tracing::debug!(error = %format!("{error:#}"), "BlueZ was not asked which devices are gone");
                before = None;
                true
            }
        };
        tokio::select! {
            () = backend.device_gone.notified() => {}
            () = backend.keyring.becomes(!open) => {}
            () = tokio::time::sleep(AGAIN), if again => {}
        }
    }
}

async fn forget_them(backend: &BluezBackend, now: &Look, gone: &BTreeSet<String>) -> Left {
    let mut left = Left::Nothing;
    for device_key in gone {
        let gate = crate::task::device_gate(device_key);
        let _exclusive = gate.lock().await;
        // It may have come again while somebody else had the gate.
        let still = Look::at(backend).await;
        if !still.is_ok_and(|it| now.and(&it).contains(device_key)) {
            return Left::LookAgain;
        }
        let open = backend.keyring.seen() == Keyring::Open;
        // The others are tried all the same.
        if let Err(error) = backend.keyring.forget(device_key).await {
            left = Left::AKey;
            let error = format!("{error:#}");
            if open {
                tracing::warn!(%device_key, error, "a device is gone, and its key may still be in the keyring");
            } else {
                tracing::debug!(%device_key, error, "a device is gone, and waits for the keyring");
            }
            continue;
        }
        tracing::info!(%device_key, "a device was removed by somebody else; nothing of it is kept");
        if let Err(error) = backend.nothing_is_left_of(device_key).await {
            tracing::debug!(error = %format!("{error:#}"), "the state after that is not known");
        }
    }
    left
}

/// Whether BlueZ does not have this device any more, by two looks. One is enough to see that it
/// has it.
pub(super) async fn is_gone(backend: &BluezBackend, device_key: &str) -> Result<bool> {
    let before = Look::at(backend).await?;
    if !before.missing.contains(device_key) {
        return Ok(false);
    }
    tokio::time::sleep(BETWEEN).await;
    Ok(before.and(&Look::at(backend).await?).contains(device_key))
}

#[cfg(test)]
mod tests;
