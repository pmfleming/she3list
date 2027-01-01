use super::{AccountKey, KEY_TYPE, Keyring, made_up::Store};
use crate::test_bus::Bus;
use bt_api::{model::Keyring as Seen, refusals::Trouble};
use shelllist_daemon_core::socket::{Refused, Secret};
use shelllist_daemon_tokio::frames::refusal;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{sync::broadcast, time::Instant};

const SCHEMA: (&str, &str) = (
    "xdg:schema",
    "org.laufan.BluetoothDaemon.FastPairAccountKey",
);

fn bytes(number: u8) -> [u8; 16] {
    let mut key = [number; 16];
    key[0] = KEY_TYPE;
    key
}

fn key(number: u8) -> AccountKey {
    Secret::new(bytes(number))
}

/// The keyring of the daemon, and the one of the session.
struct Rig {
    store: Store,
    keyring: Arc<Keyring>,
    changes: broadcast::Receiver<()>,
    watching: tokio::task::JoinHandle<()>,
    bus: Bus,
}

impl Rig {
    fn new() -> Self {
        let (changed, changes) = broadcast::channel(64);
        Self {
            store: Store::default(),
            keyring: Arc::new(Keyring::new(changed)),
            changes,
            watching: tokio::spawn(async {}),
            bus: Bus::new(),
        }
    }

    async fn serve(&self) -> zbus::Connection {
        self.store.serve(self.bus.builder()).await
    }

    async fn watch(&mut self) {
        let (keyring, bus) = (Arc::clone(&self.keyring), self.bus.connection().await);
        self.watching = tokio::spawn(async move { keyring.watch(bus).await });
    }

    /// Whoever is told of changes knows then that it is so.
    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let wait = async {
            while !done(self) {
                let _ = self.changes.recv().await;
            }
        };
        let wait = tokio::time::timeout(Duration::from_secs(10), wait).await;
        wait.unwrap_or_else(|_| panic!("never: {what}"));
    }

    async fn is(&mut self, seen: Seen) {
        let what = format!("{seen:?}");
        self.until(&what, |rig| rig.keyring.seen() == seen).await;
    }

    fn has(&self, device: &str) -> Option<[u8; 16]> {
        self.keyring.key(device).map(|key| *key.reveal_secret())
    }

    fn kept_for(&self, device: &str) -> Vec<Vec<u8>> {
        self.store.secrets("device", device)
    }

    fn nobody_was_asked(&self) {
        for window in ["Unlock", "Prompt"] {
            assert_eq!(self.store.done(window), 0, "{window}");
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.watching.abort();
    }
}

fn said(result: anyhow::Result<()>) -> Trouble {
    match refusal::<Trouble>(result.unwrap_err()) {
        Refused::Said(why) => why,
        other => panic!("{other:?}"),
    }
}

/// A key is saved, found again by the next daemon, replaced, and deleted. Next to it are
/// things of others, and things of ours that are no key.
#[tokio::test]
async fn a_key_is_kept_in_the_keyring_and_nowhere_else() {
    let mut rig = Rig::new();
    rig.store.put(&[("application", "mail")], b"not ours");
    rig.store.put(&[SCHEMA, ("device", "torn")], b"short");
    rig.store.put(&[SCHEMA, ("device", "wrong")], &[9; 16]);
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    for device in ["torn", "wrong", "lantern"] {
        assert_eq!(rig.has(device), None, "{device}");
    }

    rig.keyring.save("lantern", key(1)).await.unwrap();
    rig.keyring.save("speaker", key(2)).await.unwrap();
    assert_eq!(rig.has("lantern"), Some(bytes(1)));
    rig.keyring.save("lantern", key(3)).await.unwrap();
    assert_eq!(rig.has("lantern"), Some(bytes(3)));
    assert_eq!(rig.kept_for("lantern"), [bytes(3)]);

    // The next daemon.
    rig.watching.abort();
    rig.keyring.close().await;
    assert_eq!(rig.keyring.seen(), Seen::Away);
    assert_eq!(rig.has("lantern"), None, "a copy is left");
    rig.watch().await;
    rig.is(Seen::Open).await;
    assert_eq!(rig.has("lantern"), Some(bytes(3)));
    assert_eq!(rig.has("speaker"), Some(bytes(2)));

    rig.keyring.forget("lantern").await.unwrap();
    assert_eq!(rig.has("lantern"), None);
    assert!(rig.kept_for("lantern").is_empty());
    assert_eq!(rig.has("speaker"), Some(bytes(2)));
    // One without a key.
    rig.keyring.forget("keyboard").await.unwrap();
    assert_eq!(rig.store.secrets("application", "mail"), [b"not ours"]);
    rig.nobody_was_asked();
}

/// While it is locked there are no keys, not even the ones that were there, and nothing is
/// saved or deleted. Its owner opens it, and all goes on.
#[tokio::test]
async fn a_locked_keyring_is_waited_for() {
    let mut rig = Rig::new();
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    rig.keyring.save("lantern", key(1)).await.unwrap();

    rig.store.lock(&service, true).await;
    rig.is(Seen::Locked).await;
    assert_eq!(rig.has("lantern"), None);
    let saved = rig.keyring.save("speaker", key(2)).await;
    assert_eq!(said(saved), Trouble::KeyringLocked);
    let forgotten = rig.keyring.forget("lantern").await;
    assert_eq!(said(forgotten), Trouble::KeyringLocked);
    assert_eq!(rig.kept_for("lantern"), [bytes(1)]);
    // This one has none, which the keyring says also when it is locked.
    rig.keyring.forget("keyboard").await.unwrap();

    let waits = AtomicUsize::new(0);
    let end = Instant::now() + Duration::from_secs(20);
    let opened = rig.keyring.opened(end, || {
        waits.fetch_add(1, Ordering::SeqCst);
    });
    let unlocks = async {
        while waits.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        rig.store.lock(&service, false).await;
    };
    let (opened, ()) = tokio::join!(opened, unlocks);
    opened.unwrap();
    rig.is(Seen::Open).await;
    assert_eq!(rig.has("lantern"), Some(bytes(1)));
    rig.nobody_was_asked();
}

/// Who waits for it is told why, and not for longer than it wants to wait.
#[tokio::test]
async fn the_wait_ends_with_the_reason() {
    let mut rig = Rig::new();
    rig.watch().await;
    let soon = || Instant::now() + Duration::from_millis(50);
    let waits = AtomicUsize::new(0);
    let count = || {
        waits.fetch_add(1, Ordering::SeqCst);
    };
    let away = rig.keyring.opened(soon(), count).await;
    assert_eq!(said(away), Trouble::KeyringAway);
    assert!(waits.load(Ordering::SeqCst) > 0);
    let saved = rig.keyring.save("lantern", key(1)).await;
    assert_eq!(said(saved), Trouble::KeyringAway);

    rig.store.kept().locked = true;
    let _service = rig.serve().await;
    let locked = rig.keyring.opened(soon(), || {}).await;
    assert_eq!(said(locked), Trouble::KeyringLocked);
    rig.nobody_was_asked();
}

/// A keyring that comes after the daemon is found by itself, and so is one that comes back.
#[tokio::test]
async fn a_keyring_comes_and_goes() {
    let mut rig = Rig::new();
    rig.store.put(&[SCHEMA, ("device", "lantern")], &bytes(1));
    rig.watch().await;
    for _ in 0..2 {
        let service = rig.serve().await;
        rig.is(Seen::Open).await;
        assert_eq!(rig.has("lantern"), Some(bytes(1)));
        service.close().await.unwrap();
        rig.is(Seen::Away).await;
        assert_eq!(rig.has("lantern"), None);
        // It had one, so this is no device without a key.
        let forgotten = rig.keyring.forget("lantern").await;
        assert_eq!(said(forgotten), Trouble::KeyringAway);
    }
}

/// A device is forgotten while nobody can say whether it has a key. It goes as soon as the
/// keyring is there, and is not used in between.
#[tokio::test]
async fn a_key_that_nobody_knew_of_is_deleted_later() {
    let mut rig = Rig::new();
    rig.store.put(&[SCHEMA, ("device", "lantern")], &bytes(1));
    rig.store.put(&[SCHEMA, ("device", "speaker")], &bytes(2));
    rig.watch().await;
    rig.keyring.forget("lantern").await.unwrap();
    assert_eq!(rig.kept_for("lantern"), [bytes(1)]);
    let _service = rig.serve().await;
    rig.is(Seen::Open).await;
    assert!(rig.kept_for("lantern").is_empty());
    assert_eq!(rig.has("lantern"), None);
    assert_eq!(rig.has("speaker"), Some(bytes(2)));
}

/// Where it would open a window, it is as good as locked. The window does not come.
#[tokio::test]
async fn a_keyring_that_wants_to_ask_first_is_not_let() {
    let mut rig = Rig::new();
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    rig.keyring.save("lantern", key(1)).await.unwrap();
    rig.store.kept().asks = true;
    let saved = rig.keyring.save("speaker", key(2)).await;
    assert_eq!(said(saved), Trouble::KeyringLocked);
    assert_eq!(rig.has("speaker"), None);
    let forgotten = rig.keyring.forget("lantern").await;
    assert_eq!(said(forgotten), Trouble::KeyringLocked);
    assert_eq!(rig.store.done("Dismiss"), 2);
    rig.nobody_was_asked();

    // It has no place for anything: that is as good as none.
    {
        let mut kept = rig.store.kept();
        (kept.asks, kept.homeless) = (false, true);
    }
    let saved = rig.keyring.save("speaker", key(2)).await;
    assert_eq!(said(saved), Trouble::KeyringAway);
    rig.store.say(&service).await;
    rig.is(Seen::Away).await;
}

/// A key is in no error, no `{:?}` and no line of the log, whatever goes wrong with it.
#[tokio::test]
async fn a_key_is_never_shown() {
    let mut rig = Rig::new();
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    let secret = key(0xAB);
    let shown = format!("{secret:?}");
    rig.store.kept().fails = true;
    let error = rig.keyring.save("lantern", secret).await.unwrap_err();
    let wrong = rig.keyring.save("lantern", Secret::new([0xAB; 16])).await;
    let wrong = wrong.unwrap_err();
    for text in [
        shown,
        format!("{error:#} {error:?}"),
        format!("{wrong:#} {wrong:?}"),
    ] {
        let text = text.to_lowercase();
        for form in ["abab", "ab, ab", "171, 171", "ab:ab"] {
            assert!(!text.contains(form), "{text}");
        }
    }
    assert_eq!(rig.has("lantern"), None);
    assert!(rig.kept_for("lantern").is_empty());
}
