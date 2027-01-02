use super::{
    AccountKey, KEY_TYPE, Kept, Keyring,
    made_up::{Owner, Store},
};
use crate::{identity::DeviceIdentityRegistry, task::Stopping, test_bus::Bus};
use bt_api::{
    model::Keyring as Seen,
    refusals::{NotOpened, Trouble},
};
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
            keyring: Arc::new(Keyring::new(DeviceIdentityRegistry::in_memory(), changed)),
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
        match self.keyring.kept(device)? {
            Kept::Key(key) => Some(*key.reveal_secret()),
            Kept::Locked | Kept::Several => None,
        }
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
/// saved or deleted. Its owner opens it, and all goes on. A device that went in the meantime
/// has no key any more.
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
    rig.store.kept().locked = false;
    rig.keyring.save("speaker", key(2)).await.unwrap();
    rig.store.lock(&service, true).await;
    rig.is(Seen::Locked).await;
    rig.keyring.forget("speaker").await.unwrap();
    assert_eq!(rig.keyring.owed(), 1);
    assert_eq!(rig.kept_for("speaker"), [bytes(2)]);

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
    assert_eq!(rig.has("speaker"), None);
    assert!(rig.kept_for("speaker").is_empty());
    assert_eq!(rig.keyring.owed(), 0);
    rig.nobody_was_asked();
}

/// It is opened with little time left. Whoever waits hears of it, and does not find out at the
/// next look, when it is too late.
#[tokio::test]
async fn a_keyring_that_opens_just_in_time_is_in_time() {
    let mut rig = Rig::new();
    let keyring = Arc::get_mut(&mut rig.keyring).unwrap();
    keyring.between_looks = Duration::from_secs(60);
    rig.store.kept().locked = true;
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Locked).await;
    let waits = tokio::sync::Notify::new();
    let end = Instant::now() + Duration::from_secs(10);
    let opened = rig.keyring.opened(end, || waits.notify_one());
    let unlocks = async {
        waits.notified().await;
        rig.store.lock(&service, false).await;
    };
    let (opened, ()) = tokio::join!(opened, unlocks);
    opened.unwrap();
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
    rig.is(Seen::Locked).await;
    assert_eq!(rig.keyring.waiting(), 0);
    let end = soon();
    let locked = rig.keyring.opened(end, || {
        // Whoever is told of changes knows then that a device waits.
        assert_eq!(rig.keyring.waiting(), 1);
    });
    assert_eq!(said(locked.await), Trouble::KeyringLocked);
    assert_eq!(rig.keyring.waiting(), 0);
    rig.nobody_was_asked();
}

/// A person asks for the window, and does nothing with it. It does not stay for ever.
#[tokio::test]
async fn a_window_that_nobody_answers_is_taken_away() {
    let mut rig = Rig::new();
    let keyring = Arc::get_mut(&mut rig.keyring).unwrap();
    keyring.window_limit = Duration::from_millis(300);
    rig.store.kept().locked = true;
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Locked).await;
    let late = Err(Refused::Said(NotOpened::Late));
    // Two at once have one window and one answer.
    let goes_on = Stopping::default();
    let (one, other) = tokio::join!(rig.keyring.open(&goes_on), rig.keyring.open(&goes_on));
    assert_eq!((one, other), (late.clone(), late));
    assert_eq!(
        (rig.store.done("Prompt"), rig.store.done("Dismiss")),
        (1, 1)
    );
    assert_eq!(rig.keyring.seen(), Seen::Locked);

    // The next one is another window. Then the keyring is open, and needs none.
    rig.store.kept().owner = Owner::TypesThePassword;
    rig.keyring.open(&goes_on).await.unwrap();
    assert_eq!(rig.keyring.seen(), Seen::Open);
    rig.keyring.open(&goes_on).await.unwrap();
    assert_eq!(
        (rig.store.done("Prompt"), rig.store.done("Dismiss")),
        (2, 1)
    );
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
    }
}

/// A device is forgotten while nobody can say whether it has a key. It goes as soon as the
/// keyring is there, and is not used in between. Until then it is said that it is owed.
#[tokio::test]
async fn a_key_that_nobody_knew_of_is_deleted_later() {
    let mut rig = Rig::new();
    rig.store.put(&[SCHEMA, ("device", "lantern")], &bytes(1));
    rig.store.put(&[SCHEMA, ("device", "speaker")], &bytes(2));
    rig.watch().await;
    rig.keyring.forget("lantern").await.unwrap();
    assert_eq!(rig.kept_for("lantern"), [bytes(1)]);
    assert_eq!(rig.keyring.owed(), 1);
    // The bus goes, and it is owed all the same.
    rig.watching.abort();
    rig.keyring.close().await;
    assert_eq!(rig.keyring.owed(), 1);
    rig.watch().await;
    let _service = rig.serve().await;
    rig.is(Seen::Open).await;
    assert_eq!(rig.keyring.owed(), 0);
    assert!(rig.kept_for("lantern").is_empty());
    assert_eq!(rig.has("lantern"), None);
    assert_eq!(rig.has("speaker"), Some(bytes(2)));
}

/// Where it would open a window, it is as good as locked. The window does not come, and the
/// daemon does not ask over and over.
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
    rig.keyring.forget("lantern").await.unwrap();
    assert_eq!(rig.keyring.owed(), 1);
    assert_eq!(rig.store.done("Dismiss"), 2);
    for _ in 0..3 {
        rig.keyring.look(false).await;
    }
    assert_eq!(rig.store.done("Dismiss"), 3);
    // It is still there, and no one that the device would use or could be given beside it.
    assert_eq!(rig.has("lantern"), None);
    let in_the_way = rig.keyring.has_none("lantern");
    assert_eq!(said(in_the_way), Trouble::KeyLocked);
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

/// A keyring that puts what it was sent into its error, and a daemon that logs errors: the key
/// is in neither.
#[tokio::test]
async fn an_error_that_repeats_the_key_is_thrown_away() {
    let mut rig = Rig::new();
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    rig.store.kept().repeats = true;
    let error = rig.keyring.save("lantern", key(0xAB)).await.unwrap_err();
    let text = format!("{error:#} {error:?}").to_lowercase();
    for form in ["abab", "ab, ab", "171, 171", "made up"] {
        assert!(!text.contains(form), "{text}");
    }
}

/// Somebody else talks to the keyring until after the end. That it is open then does not
/// matter any more.
#[tokio::test]
async fn an_open_keyring_after_the_end_is_too_late() {
    let mut rig = Rig::new();
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    let keyring = Arc::clone(&rig.keyring);
    let line = keyring.line.lock().await;
    let end = Instant::now() + Duration::from_millis(100);
    let opened = rig.keyring.opened(end, || {});
    let opened = tokio::time::timeout(Duration::from_secs(20), opened).await;
    assert!(opened.expect("it waits for somebody else").is_err());
    drop(line);

    // The same when the keyring itself is slow.
    rig.store.kept().slow = Duration::from_millis(600);
    let end = Instant::now() + Duration::from_millis(100);
    assert!(rig.keyring.opened(end, || {}).await.is_err());
}

/// Keys are where new ones go. What another collection has is not read and not deleted.
#[tokio::test]
async fn only_the_default_collection_counts() {
    let mut rig = Rig::new();
    rig.store
        .put_elsewhere(&[SCHEMA, ("device", "lantern")], &bytes(1));
    rig.store.put(&[SCHEMA, ("device", "speaker")], &bytes(2));
    rig.store
        .put_elsewhere(&[SCHEMA, ("device", "speaker")], &bytes(3));
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    assert_eq!(rig.has("lantern"), None);
    assert_eq!(rig.has("speaker"), Some(bytes(2)));
    rig.keyring.forget("speaker").await.unwrap();
    assert_eq!(rig.kept_for("speaker"), [bytes(3)]);
}

/// Nobody can tell which of several is the one that the device has, and one that is locked may
/// be it. So the device uses none and is given none, and says why. To forget it deletes them.
#[tokio::test]
async fn several_keys_or_a_locked_one_are_no_key() {
    let mut rig = Rig::new();
    for (number, more) in [(1, "a"), (2, "b"), (3, "c")] {
        let attributes = [SCHEMA, ("device", "lantern"), ("more", more)];
        rig.store.put(&attributes, &bytes(number));
    }
    rig.store.put(&[SCHEMA, ("device", "speaker")], &bytes(4));
    rig.store.put(&[SCHEMA, ("device", "keyboard")], &bytes(5));
    rig.store.lock_only("device", "speaker", true);
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    assert_eq!(rig.has("lantern"), None);
    assert_eq!(rig.has("speaker"), None);
    assert_eq!(rig.has("keyboard"), Some(bytes(5)));
    let why = |device| said(rig.keyring.has_none(device));
    assert_eq!(why("lantern"), Trouble::SeveralKeys);
    assert_eq!(why("speaker"), Trouble::KeyLocked);
    assert_eq!(why("keyboard"), Trouble::HasKey);

    rig.keyring.forget("lantern").await.unwrap();
    assert!(rig.kept_for("lantern").is_empty());
    rig.keyring.has_none("lantern").unwrap();
    // The other one is owed, until it can be deleted.
    rig.keyring.forget("speaker").await.unwrap();
    assert_eq!((rig.keyring.owed(), rig.kept_for("speaker").len()), (1, 1));
    service.close().await.unwrap();
    rig.is(Seen::Away).await;
    rig.store.lock_only("device", "speaker", false);
    let _service = rig.serve().await;
    rig.is(Seen::Open).await;
    assert_eq!((rig.keyring.owed(), rig.kept_for("speaker").len()), (0, 0));
}

/// What cannot be saved as owed is not said to be forgotten.
#[tokio::test]
async fn a_deletion_that_cannot_be_remembered_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("state/device-identities.json");
    let identities = DeviceIdentityRegistry::load(file.clone()).unwrap();
    let keyring = Keyring::new(Arc::clone(&identities), broadcast::channel(1).0);
    std::fs::create_dir_all(&file).unwrap();
    assert!(keyring.forget("lantern").await.is_err());
    assert_eq!(keyring.owed(), 0);
    std::fs::remove_dir(&file).unwrap();
    keyring.forget("lantern").await.unwrap();
    assert_eq!(keyring.owed(), 1);
    // The next daemon knows it, and that is all that it knows.
    let next = DeviceIdentityRegistry::load(file).unwrap();
    assert_eq!(Keyring::new(next, broadcast::channel(1).0).owed(), 1);
}
