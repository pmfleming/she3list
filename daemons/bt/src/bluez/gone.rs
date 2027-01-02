//! A device and its account key of Fast Pair go together, also when somebody else has BlueZ
//! remove the device, and also when nobody was there to see that.
//!
//! For this nothing is remembered but what is known anyway: which devices have a key, and what
//! BlueZ has. A device that has a key, and that BlueZ does not have although it has its adapter,
//! is taken as removed, but not at the first look: a list can be short for a moment, when BlueZ
//! or an adapter comes or goes. It has to be missing twice, some seconds apart, with the same
//! BlueZ and the same adapters. That is looked at whenever a device goes, whenever BlueZ is
//! watched anew, and whenever the keyring is open again.
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};

use anyhow::Result;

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

/// What became of the keys of devices that are gone.
enum Keys {
    Deleted,
    /// It is not certain any more that they are gone.
    LookAgain,
    NotDeleted,
}

pub(super) async fn run(backend: &BluezBackend) {
    let mut before: Option<Look> = None;
    loop {
        backend.keyring.becomes(true).await;
        tokio::time::sleep(before.as_ref().map_or(SETTLE, |_| BETWEEN)).await;
        let again = match Look::at(backend).await {
            Ok(mut now) => {
                now.missing
                    .retain(|it| backend.identities.key_note(it) == KeyNote::HasOne);
                let gone = before.take().map(|it| it.and(&now)).unwrap_or_default();
                let keys = delete_their_keys(backend, &now, &gone).await;
                if matches!(keys, Keys::LookAgain) {
                    continue;
                }
                if now.missing.len() > gone.len() {
                    before = Some(now);
                    continue;
                }
                matches!(keys, Keys::NotDeleted)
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
            () = backend.keyring.becomes(false) => {}
            () = tokio::time::sleep(AGAIN), if again => {}
        }
    }
}

async fn delete_their_keys(backend: &BluezBackend, now: &Look, gone: &BTreeSet<String>) -> Keys {
    let mut keys = Keys::Deleted;
    for device_key in gone {
        let gate = crate::task::device_gate(device_key);
        let _exclusive = gate.lock().await;
        // It may have come again while somebody else had the gate.
        let still = Look::at(backend).await;
        if !still.is_ok_and(|it| now.and(&it).contains(device_key)) {
            return Keys::LookAgain;
        }
        tracing::info!(%device_key, "a device was removed by somebody else; its key goes too");
        // The others are tried all the same.
        if let Err(error) = backend.keyring.forget(device_key).await {
            tracing::warn!(%device_key, error = %format!("{error:#}"), "a device is gone, and its key may still be in the keyring");
            keys = Keys::NotDeleted;
        }
    }
    if !gone.is_empty()
        && let Err(error) = backend.identities.flush().await
    {
        tracing::warn!(error = %format!("{error:#}"), "that a key was deleted is not written down");
    }
    keys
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
mod tests {
    use super::Look;

    fn look(bluez: &str, adapters: u64, missing: &[&str]) -> Look {
        Look {
            bluez: bluez.into(),
            adapters,
            missing: missing.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn only_what_is_missing_twice_under_the_same_circumstances_is_gone() {
        let before = look(":1.5", 2, &["a", "b"]);
        let both = before.and(&look(":1.5", 2, &["b", "c"]));
        assert_eq!(both.into_iter().collect::<Vec<_>>(), ["b"]);
        assert!(before.and(&look(":1.5", 2, &[])).is_empty());
        // Another BlueZ, and an adapter that came or went.
        assert!(before.and(&look(":1.6", 2, &["a", "b"])).is_empty());
        assert!(before.and(&look(":1.5", 3, &["a", "b"])).is_empty());
    }
}
