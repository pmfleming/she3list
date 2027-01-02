//! A device goes with all that the daemon has of it, its account key of Fast Pair too: also when
//! somebody else has BlueZ remove the device. But only on the word of BlueZ, which this daemon
//! has to hear. What the daemon remembers and BlueZ does not list is no reason to delete
//! anything: BlueZ may have lost its list. Such a device is told as left over, see
//! [`bt_api::model::LeftOver`], and goes when a person asks for it.
//!
//! BlueZ says the same of its devices when their adapter is pulled out, and when it stops. So its
//! word counts only if the device is still missing some seconds later, and once more some seconds
//! after that, with the same BlueZ and without an adapter that came or went since. Otherwise it
//! is forgotten. Once it counts, it is remembered until the keyring lets the key go, or until the
//! device is paired again, but never on the disk: the next daemon has only the list.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use bt_api::model::Keyring;
use tokio::sync::Notify;

use super::{BluezBackend, snapshot::objects};
use crate::identity::{KeyNote, Missing};

/// An adapter that is pulled out takes its devices along, and they go first.
const SETTLE: Duration = Duration::from_secs(1);
/// From one look to the next.
const BETWEEN: Duration = Duration::from_secs(5);
/// After a key could not be deleted, or BlueZ did not answer.
const AGAIN: Duration = Duration::from_secs(60);

/// Under which circumstances something was said or seen. What was not under the same says
/// nothing together.
#[derive(Clone, Debug, PartialEq, Eq)]
struct When {
    /// The owner of the name of BlueZ on the bus.
    bluez: String,
    /// How often an adapter had come or gone by then.
    adapters: u64,
}

/// What BlueZ did not have at one moment.
struct Look {
    when: When,
    missing: Missing,
}

impl Look {
    async fn at(backend: &BluezBackend) -> Result<Self> {
        // Before the question: what changes during it makes this look and the next one differ.
        let adapters = backend.goings.adapters.load(Ordering::Acquire);
        let (bluez, objects) = objects::ask(&backend.system_bus).await?;
        let there = objects::all_devices(&objects)?;
        Ok(Self {
            when: When { bluez, adapters },
            missing: backend.identities.missing(&there),
        })
    }

    fn has_missed(&self, device_key: &str, when: &When) -> bool {
        self.when == *when && self.missing.devices.contains(device_key)
    }
}

/// What BlueZ has said of devices that go, as long as it is not certain what that means.
#[derive(Default)]
pub(super) struct Goings {
    /// How often an adapter came or went.
    adapters: AtomicU64,
    heard: Mutex<Heard>,
    announced: Notify,
    /// It is certain of one more.
    certain: Notify,
}

#[derive(Default)]
struct Heard {
    /// The one that is listened to, by its name on the bus.
    bluez: String,
    /// The devices that this one had paired at any time since, and that it has still. That another
    /// one goes says nothing: BlueZ makes an object of everything that a search finds, and takes it
    /// away again, also of a device whose pairing it has lost.
    paired: BTreeSet<String>,
    /// The devices that are gone by its word.
    gone: BTreeMap<String, Gone>,
    words: u64,
    /// Those that this daemon has removed now.
    here: BTreeSet<String>,
}

pub(super) struct RemovedHere<'a>(&'a Goings, &'a str);

impl Drop for RemovedHere<'_> {
    fn drop(&mut self) {
        self.0.heard().here.remove(self.1);
    }
}

#[derive(Clone)]
struct Gone {
    when: When,
    /// A device can go twice.
    word: u64,
}

impl Goings {
    /// From now on nothing is missed that `bluez` says. What was said before is forgotten.
    pub(super) fn begin(&self, bluez: String, paired: BTreeSet<String>) {
        self.an_adapter_changed();
        let mut heard = self.heard();
        *heard = Heard {
            bluez,
            paired,
            here: std::mem::take(&mut heard.here),
            ..Heard::default()
        };
    }

    pub(super) fn an_adapter_changed(&self) {
        self.adapters.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn saw_paired(&self, device_key: &str) {
        let mut heard = self.heard();
        if !heard.paired.contains(device_key) {
            heard.paired.insert(device_key.into());
        }
    }

    /// BlueZ has said so, and does not have it any more.
    pub(super) fn heard_gone(&self, device_key: &str) {
        let mut heard = self.heard();
        // If a search finds it after that, it is not paired, and that it goes again says nothing.
        if !heard.paired.remove(device_key) {
            return;
        }
        heard.words += 1;
        let gone = Gone {
            when: When {
                bluez: heard.bluez.clone(),
                adapters: self.adapters.load(Ordering::Acquire),
            },
            word: heard.words,
        };
        heard.gone.insert(device_key.into(), gone);
        self.announced.notify_one();
    }

    /// For as long as what this gives lives, the daemon itself has BlueZ remove the device.
    pub(super) fn is_removed_here<'a>(&'a self, device_key: &'a str) -> RemovedHere<'a> {
        self.heard().here.insert(device_key.into());
        RemovedHere(self, device_key)
    }

    pub(super) fn is_being_removed(&self, device_key: &str) -> bool {
        self.heard().here.contains(device_key)
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        self.heard
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

pub(super) async fn run(backend: &BluezBackend) {
    tokio::join!(finds_out(backend), forgets(backend));
}

/// Finds out of which devices the word of BlueZ counts.
async fn finds_out(backend: &BluezBackend) {
    let goings = &backend.goings;
    loop {
        while goings.heard().gone.is_empty() {
            goings.announced.notified().await;
        }
        tokio::time::sleep(SETTLE).await;
        let gone = goings.heard().gone.clone();
        let looks = two_looks(backend).await;
        if let Err(error) = &looks {
            tracing::debug!(error = %format!("{error:#}"), "BlueZ was not asked which devices are gone");
        }
        for (device_key, said) in gone {
            {
                let mut heard = goings.heard();
                // It came again and went again. That is another word, and has its own looks.
                if (heard.gone.get(&device_key)).is_some_and(|it| it.word != said.word) {
                    continue;
                }
                heard.gone.remove(&device_key);
            }
            let counts = looks.as_ref().is_ok_and(|looks| {
                let mut looks = looks.iter();
                looks.all(|it| it.has_missed(&device_key, &said.when))
            });
            tracing::debug!(%device_key, counts, "BlueZ has said that a device is gone");
            if counts {
                backend.identities.note_removed(&device_key);
            }
        }
        goings.certain.notify_one();
        let _ = backend.changes.send(());
    }
}

async fn two_looks(backend: &BluezBackend) -> Result<[Look; 2]> {
    let before = Look::at(backend).await?;
    tokio::time::sleep(BETWEEN).await;
    Ok([before, Look::at(backend).await?])
}

/// Forgets the devices that were removed, each as soon as its key can be deleted.
async fn forgets(backend: &BluezBackend) {
    loop {
        let open = backend.keyring.seen() == Keyring::Open;
        let mut again = false;
        for device_key in backend.identities.removed() {
            // The key of one that has one is waited for, and the keyring says when it opens.
            if open || backend.identities.key_note(&device_key) != KeyNote::HasOne {
                again |= !forget(backend, &device_key, open).await;
            }
        }
        tokio::select! {
            () = backend.goings.certain.notified() => {}
            () = backend.keyring.becomes(!open) => {}
            () = tokio::time::sleep(AGAIN), if again => {}
        }
    }
}

/// Whether it is done, or the keyring says when to try again.
async fn forget(backend: &BluezBackend, device_key: &str, open: bool) -> bool {
    let gate = crate::task::device_gate(device_key);
    let _exclusive = gate.lock().await;
    // It may have come again since, and if it is paired it was not removed.
    match Look::at(backend).await {
        Ok(now) if now.missing.devices.contains(device_key) => {}
        // Its adapter was pulled out since. It says nothing until that returns.
        Ok(now) if now.missing.with_their_adapter.contains(device_key) => return false,
        Ok(_) => {
            // If BlueZ does not have it later, that is for another reason.
            backend.identities.is_not_removed(device_key);
            return true;
        }
        Err(error) => {
            tracing::debug!(error = %format!("{error:#}"), "BlueZ was not asked whether a device is still gone");
            return false;
        }
    }
    if !backend.identities.removed().contains(device_key) {
        return true;
    }
    if let Err(error) = backend.keyring.forget(device_key).await {
        let error = format!("{error:#}");
        if open {
            tracing::warn!(%device_key, error, "a device is gone, and its key may still be in the keyring");
        } else {
            tracing::debug!(%device_key, error, "a device is gone, and waits for the keyring");
        }
        return !open;
    }
    tracing::info!(%device_key, "a device was removed by somebody else; nothing of it is kept");
    if let Err(error) = backend.nothing_is_left_of(device_key).await {
        tracing::debug!(error = %format!("{error:#}"), "the state after that is not known");
    }
    let _ = backend.changes.send(());
    true
}

/// Whether BlueZ does not have this device any more, by two looks. One is enough to see that it
/// has it. For a person who wants it removed, and so nobody has to have said anything, and its
/// adapter may be gone too.
pub(super) async fn is_left_over(backend: &BluezBackend, device_key: &str) -> Result<bool> {
    let is_missing = |look: &Look| {
        let Missing {
            devices,
            with_their_adapter,
        } = &look.missing;
        devices.contains(device_key) || with_their_adapter.contains(device_key)
    };
    let before = Look::at(backend).await?;
    if !is_missing(&before) {
        return Ok(false);
    }
    tokio::time::sleep(BETWEEN).await;
    let now = Look::at(backend).await?;
    Ok(now.when == before.when && is_missing(&now))
}

#[cfg(test)]
mod tests;
