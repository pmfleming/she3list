use super::{
    AccountKey, KEY_TYPE, Kept, Keyring, LIMIT,
    made_up::{Owner, Store},
};
use crate::{
    identity::{DeviceIdentityRegistry, KeyNote},
    task::Stopping,
    test_bus::Bus,
};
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
    identities: Arc<DeviceIdentityRegistry>,
    changes: broadcast::Receiver<()>,
    watching: tokio::task::JoinHandle<()>,
    bus: Bus,
}

impl Rig {
    fn new() -> Self {
        let (changed, changes) = broadcast::channel(64);
        let identities = DeviceIdentityRegistry::in_memory();
        Self {
            store: Store::default(),
            keyring: Arc::new(Keyring::new(Arc::clone(&identities), changed)),
            identities,
            changes,
            watching: tokio::spawn(async {}),
            bus: Bus::new(),
        }
    }

    /// Of another one nothing is noted. Gives its opaque key.
    fn remembers_a_device(&self) -> String {
        let address = "02:00:00:00:00:01".parse().unwrap();
        self.identities.promote_device("hci0", address)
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
    rig.store.kept().locked = false;
    rig.keyring.save("speaker", key(2)).await.unwrap();
    rig.store.lock(&service, true).await;
    rig.is(Seen::Locked).await;
    let forgotten = rig.keyring.forget("speaker").await;
    assert_eq!(said(forgotten), Trouble::KeyringLocked);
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
    assert_eq!(rig.has("speaker"), Some(bytes(2)));
    rig.keyring.forget("speaker").await.unwrap();
    assert!(rig.kept_for("speaker").is_empty());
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

/// A device and its key go together. Only one that has a key is held up by a keyring that
/// cannot be asked, and the daemon knows which one that is: from before, or from the search.
#[tokio::test]
async fn only_a_device_with_a_key_waits_for_the_keyring_to_go() {
    let mut rig = Rig::new();
    let lantern = rig.remembers_a_device();
    rig.store.put(&[SCHEMA, ("device", &lantern)], &bytes(1));
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    service.close().await.unwrap();
    rig.is(Seen::Away).await;
    let away = rig.keyring.forget(&lantern).await;
    assert_eq!(said(away), Trouble::KeyringAway);
    rig.keyring.forget("keyboard").await.unwrap();

    // Some find nothing while they are locked. That is no proof.
    rig.store.kept().locked = true;
    rig.store.kept().blind = true;
    let _service = rig.serve().await;
    rig.is(Seen::Locked).await;
    let locked = rig.keyring.forget(&lantern).await;
    assert_eq!(said(locked), Trouble::KeyringLocked);
    rig.keyring.forget("keyboard").await.unwrap();

    // A daemon that never saw it open finds it all the same.
    rig.identities.note_key(&lantern, KeyNote::HasNone);
    rig.store.kept().blind = false;
    let locked = rig.keyring.forget(&lantern).await;
    assert_eq!(said(locked), Trouble::KeyringLocked);
    rig.keyring.forget("keyboard").await.unwrap();
    assert_eq!(rig.kept_for(&lantern), [bytes(1)]);
    rig.nobody_was_asked();

    // What the keyring has lost holds up nobody.
    rig.identities.note_key(&lantern, KeyNote::HasOne);
    rig.store.kept().items.clear();
    rig.store.kept().locked = false;
    rig.keyring.look(false).await;
    assert_eq!(rig.identities.key_note(&lantern), KeyNote::HasNone);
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
    assert_eq!(rig.has("lantern"), Some(bytes(1)));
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

/// It is there and busy, as at a login. It does not say when it has time again, and is asked soon.
#[tokio::test]
async fn a_keyring_that_did_not_answer_is_asked_again_soon() {
    let mut rig = Rig::new();
    rig.store.kept().slow = LIMIT + Duration::from_secs(1);
    let _service = rig.serve().await;
    rig.watch().await;
    let unanswered = async {
        while !rig.keyring.unanswered.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(4 * LIMIT, unanswered).await.unwrap();
    assert_eq!(rig.keyring.seen(), Seen::Away);
    rig.store.kept().slow = Duration::ZERO;
    rig.is(Seen::Open).await;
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
    // All of them or none: one that can be deleted stays with the one that cannot.
    let another = [SCHEMA, ("device", "speaker"), ("more", "d")];
    service.close().await.unwrap();
    rig.is(Seen::Away).await;
    rig.store.put(&another, &bytes(6));
    let _service = rig.serve().await;
    rig.is(Seen::Open).await;
    let forgotten = rig.keyring.forget("speaker").await;
    assert_eq!(said(forgotten), Trouble::KeyLocked);
    assert_eq!(rig.kept_for("speaker").len(), 2);
    rig.store.lock_only("device", "speaker", false);
    rig.keyring.forget("speaker").await.unwrap();
    assert!(rig.kept_for("speaker").is_empty());
}

/// There is one, and it does not answer: that is as good as none, and the state says so too.
#[tokio::test]
async fn a_keyring_that_is_too_slow_is_away() {
    let mut rig = Rig::new();
    let lantern = rig.remembers_a_device();
    rig.store.put(&[SCHEMA, ("device", &lantern)], &bytes(1));
    let _service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    rig.store.kept().slow = LIMIT + Duration::from_secs(1);
    let (forgotten, saved) = tokio::join!(
        rig.keyring.forget(&lantern),
        rig.keyring.save("speaker", key(2))
    );
    assert_eq!(said(forgotten), Trouble::KeyringAway);
    assert_eq!(said(saved), Trouble::KeyringAway);
    assert_eq!(rig.keyring.seen(), Seen::Away);
    assert_eq!(rig.kept_for(&lantern), [bytes(1)]);

    rig.store.kept().slow = Duration::ZERO;
    rig.is(Seen::Open).await;
    rig.keyring.forget(&lantern).await.unwrap();
    assert!(rig.kept_for(&lantern).is_empty());
}

/// That a device is to have a key is noted before the keyring has it. If the keyring does not
/// take it, the device has none and waits for nobody.
#[tokio::test]
async fn a_key_that_was_not_saved_holds_up_nobody() {
    let mut rig = Rig::new();
    let service = rig.serve().await;
    rig.watch().await;
    rig.is(Seen::Open).await;
    // It was locked just now, and has not said so yet.
    rig.store.kept().locked = true;
    let saved = rig.keyring.save("lantern", key(1)).await;
    assert_eq!(said(saved), Trouble::KeyringLocked);
    rig.keyring.forget("lantern").await.unwrap();

    // It has the key, and did not say so. So nobody knows.
    {
        let mut kept = rig.store.kept();
        (kept.locked, kept.mute) = (false, true);
    }
    rig.store.say(&service).await;
    rig.is(Seen::Open).await;
    let address = "02:00:00:00:00:02".parse().unwrap();
    let speaker = rig.identities.promote_device("hci0", address);
    let (keyring, store) = (Arc::clone(&rig.keyring), rig.store.clone());
    let (device, before) = (speaker.clone(), store.done("CreateItem"));
    let saving = tokio::spawn(async move { keyring.save(&device, key(2)).await });
    while store.done("CreateItem") == before {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    service.close().await.unwrap();
    saving.await.unwrap().unwrap_err();
    rig.is(Seen::Away).await;
    let forgotten = rig.keyring.forget(&speaker).await;
    assert_eq!(said(forgotten), Trouble::KeyringAway);
}
