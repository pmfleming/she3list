//! Giving a device its account key: the keyring, the clock and the device, in this order.
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use bt_api::{refusals::Trouble, requests::Stage};
use shelllist_daemon_tokio::frames::say;
use tokio::time::{Instant, timeout_at};

use crate::{
    backend::OperationProgress,
    keyring::{AccountKey, Keyring},
};

/// Who is given a key. The keyring and the clock are not its business.
#[async_trait]
pub(super) trait Taker: Sync {
    type Ready: Send;
    /// Everything that comes before the key.
    async fn prepare(&self) -> Result<Self::Ready>;
    /// Makes a key, and gives it to the device.
    async fn take(&self, ready: Self::Ready) -> Result<AccountKey>;
}

pub(super) fn too_late() -> anyhow::Error {
    say(
        Trouble::NotJustPaired,
        "a device takes a key only within a minute after it was paired",
    )
}

/// Everything from the wait for the keyring to the moment when the device takes the key is
/// over at `until`, whatever it waits for.
pub(super) async fn give_key<T: Taker>(
    keyring: &Keyring,
    device_key: &str,
    until: Instant,
    progress: &OperationProgress,
    taker: &T,
) -> Result<()> {
    if Instant::now() >= until {
        return Err(too_late());
    }
    // Before anything is given to the device: it would have a key that nobody else has.
    keyring
        .opened(until, || progress(Stage::WaitingForKeyring))
        .await?;
    // Only now it is certain that there is none.
    keyring.has_none(device_key)?;
    progress(Stage::Running);
    let prepared = timeout_at(until, taker.prepare()).await;
    let ready = prepared.map_err(|_| too_late())??;
    // A moment before the device gets it. The limit above counts only while something waits.
    if Instant::now() >= until {
        return Err(too_late());
    }
    let taken = timeout_at(until, taker.take(ready)).await;
    let key = taken.map_err(|_| {
        say(
            Trouble::Late,
            "the device did not say in time whether it took the key",
        )
    })??;
    // If this fails, the device has a key that nobody else has. That does no harm, and the
    // next try gives it another one. It is not said as `KeyringLocked` or `KeyringAway`: with
    // those, nothing was given to the device.
    let saved = keyring.save(device_key, key).await;
    saved.map_err(|error| anyhow!("the device has a key, and the keyring has not: {error:#}"))
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use shelllist_daemon_core::socket::{Refused, Secret};
    use shelllist_daemon_tokio::frames::refusal;
    use tokio::sync::broadcast;

    use super::*;
    use crate::{
        identity::DeviceIdentityRegistry, keyring::KEY_TYPE, keyring::made_up::Store, test_bus::Bus,
    };

    #[derive(Default)]
    struct Earphones {
        prepares: Duration,
        /// The same, without letting anybody else run.
        works: Duration,
        takes: Duration,
        took: AtomicBool,
    }

    #[async_trait]
    impl Taker for Earphones {
        type Ready = ();
        async fn prepare(&self) -> Result<()> {
            tokio::time::sleep(self.prepares).await;
            std::thread::sleep(self.works);
            Ok(())
        }
        async fn take(&self, (): ()) -> Result<AccountKey> {
            self.took.store(true, Ordering::SeqCst);
            tokio::time::sleep(self.takes).await;
            Ok(Secret::new([KEY_TYPE; 16]))
        }
    }

    /// From the wait for the keyring to the device, there is one end for all of it.
    #[tokio::test]
    async fn nothing_is_given_after_the_end_of_the_minute() {
        let (bus, store) = (Bus::new(), Store::default());
        let _service = store.serve(bus.builder()).await;
        let identities = DeviceIdentityRegistry::in_memory();
        let keyring = Arc::new(Keyring::new(identities, broadcast::channel(1).0));
        let (watched, connection) = (Arc::clone(&keyring), bus.connection().await);
        let watching = tokio::spawn(async move { watched.watch(connection).await });
        let progress: OperationProgress = Arc::new(|_| {});
        let soon = Duration::from_secs(20);
        keyring.opened(Instant::now() + soon, || {}).await.unwrap();

        let long = Duration::from_millis(900);
        let (none, short) = (Duration::ZERO, Duration::from_millis(300));
        let give = async |slow, taker: &Earphones, limit| {
            store.kept().slow = slow;
            let until = Instant::now() + limit;
            let given = give_key(&keyring, "buds", until, &progress, taker).await;
            store.kept().slow = none;
            given.map_err(|error| match refusal::<Trouble>(error) {
                Refused::Said(why) => why,
                other => panic!("{other:?}"),
            })
        };
        for (slow, taker) in [
            (long, Earphones::default()),
            (
                none,
                Earphones {
                    prepares: long,
                    ..Earphones::default()
                },
            ),
            (
                none,
                Earphones {
                    works: long,
                    ..Earphones::default()
                },
            ),
        ] {
            let given = give(slow, &taker, short).await;
            assert_eq!(given, Err(Trouble::NotJustPaired));
            assert!(!taker.took.load(Ordering::SeqCst));
        }
        // It has it perhaps, and does not say so.
        let silent = Earphones {
            takes: soon * 2,
            ..Earphones::default()
        };
        let given = give(none, &silent, Duration::from_secs(4)).await;
        assert_eq!(given, Err(Trouble::Late));
        assert!(store.secrets("device", "buds").is_empty());

        let quick = Earphones::default();
        give(none, &quick, soon).await.unwrap();
        assert_eq!(store.secrets("device", "buds"), [[KEY_TYPE; 16]]);
        // One is enough.
        let again = give(none, &Earphones::default(), soon).await;
        assert_eq!(again, Err(Trouble::HasKey));
        watching.abort();
    }
}
