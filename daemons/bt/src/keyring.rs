//! The account keys of Fast Pair, in the Secret Service of the session: what the system calls
//! its keyring.
//!
//! The daemon keeps them nowhere else, neither in a file nor in the database. While the
//! keyring is open, it has a copy of its own keys in memory; when the keyring is locked or
//! goes away, that copy goes too.
//!
//! By itself it never asks the keyring to open: that puts a window on the screen. It says that
//! the keyring is locked, and waits. Only [`Keyring::open`] brings up the window, for a person
//! who has asked for it. The password goes from that window to the keyring, and not through
//! here.
//!
//! On the way through the session bus a key is not encrypted. Whoever can listen there is the
//! same user, and can ask the keyring as well.
//!
//! What the keyring says when something goes wrong is thrown away: it may repeat what it was
//! sent, and that may be a key. The log has the method, and how it went wrong in words of our
//! own.
use std::{
    collections::HashMap,
    pin::pin,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, ensure};
use bt_api::{
    model::Keyring as Seen,
    refusals::{NotOpened, Trouble},
};
use futures::{Stream, StreamExt, stream};
use shelllist_daemon_core::socket::{Answer, Refused, Secret, Unknown};
use shelllist_daemon_tokio::frames::{refusal, say};
use tokio::{
    sync::{broadcast, watch},
    time::Instant,
};
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Variant,
    message::Type as MessageType,
};

use crate::{identity::DeviceIdentityRegistry, task::Stopping};

const SERVICE: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_INTERFACE: &str = "org.freedesktop.Secret.Prompt";
const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";
/// What tells our keys from everything else in there.
const SCHEMA: (&str, &str) = (
    "xdg:schema",
    "org.laufan.BluetoothDaemon.FastPairAccountKey",
);
/// The opaque key of the device, as the api has it. No address and no name.
const DEVICE: &str = "device";
/// No path: the keyring has nothing, or needs nothing more.
const NONE: &str = "/";

/// How long the keyring may take for one thing.
const LIMIT: Duration = Duration::from_secs(5);
/// Signals come in bursts.
const SETTLE: Duration = Duration::from_millis(100);
/// Not every keyring tells that it was opened.
const LOOK_AGAIN: Duration = Duration::from_secs(60);
const WAIT: Duration = Duration::from_secs(1);
/// How long a person may take for the window of the keyring. With what comes before and after
/// it, that is less than a caller waits.
const WINDOW_LIMIT: Duration = Duration::from_secs(150);

/// The first byte is always [`KEY_TYPE`].
pub(crate) type AccountKey = Secret<[u8; 16]>;
pub(crate) const KEY_TYPE: u8 = 0x04;

/// A secret as the service has it: the session, parameters of its encryption, the secret, and
/// what kind of text it is.
type OnTheBus = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// What the keyring has for one device. Only one that can be read and is alone is used:
/// which of several is the right one, nobody can tell.
#[derive(Clone)]
pub(crate) enum Kept {
    Key(Arc<AccountKey>),
    /// It is locked by itself, or has to be deleted and cannot be.
    Locked,
    Several,
}

impl Kept {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Key(a), Self::Key(b)) => a.reveal_secret() == b.reveal_secret(),
            (Self::Locked, Self::Locked) | (Self::Several, Self::Several) => true,
            _ => false,
        }
    }

    /// Why a device that has this is given no key.
    fn in_the_way(&self) -> anyhow::Error {
        match self {
            Self::Key(_) => say(Trouble::HasKey, "the device has an account key"),
            Self::Locked => say(
                Trouble::KeyLocked,
                "the keyring has a key of this device that is locked by itself",
            ),
            Self::Several => say(
                Trouble::SeveralKeys,
                "the keyring has several keys of this device, and none is used",
            ),
        }
    }
}

/// One for the whole daemon, whatever becomes of BlueZ. Until [`Self::watch`] runs, it is away.
pub(crate) struct Keyring {
    held: Mutex<Held>,
    /// Whoever has this talks to the service.
    line: tokio::sync::Mutex<Line>,
    /// It also remembers, across a restart, whose keys have to be deleted.
    identities: Arc<DeviceIdentityRegistry>,
    /// How many devices wait for it to be open.
    waiting: AtomicUsize,
    /// What comes of the window that is there.
    window: Mutex<Option<Window>>,
    window_limit: Duration,
    between_looks: Duration,
    changes: broadcast::Sender<()>,
}

/// `None` until it is closed.
type Window = watch::Receiver<Option<Answer<(), NotOpened>>>;

/// As long as this is there, a device waits.
struct Waiting<'a>(&'a Keyring);

impl<'a> Waiting<'a> {
    fn begins(keyring: &'a Keyring) -> Self {
        keyring.waiting.fetch_add(1, Ordering::SeqCst);
        let _ = keyring.changes.send(());
        Self(keyring)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, Ordering::SeqCst);
        let _ = self.0.changes.send(());
    }
}

#[derive(Default)]
struct Held {
    seen: Seen,
    keys: HashMap<String, Kept>,
    /// The keys that have to be deleted.
    owed: usize,
}

#[derive(Default)]
struct Line {
    bus: Option<Connection>,
    session: Option<Session>,
    /// Not before this is the keyring asked again to delete what it did not. To ask it makes it
    /// speak, and the daemon listens to that.
    put_off: Option<Instant>,
}

/// With one run of the service.
#[derive(Clone)]
struct Session {
    bus: Connection,
    owner: String,
    path: OwnedObjectPath,
}

/// What the keyring has of ours.
enum Found {
    Away,
    Locked,
    Open(HashMap<String, Kept>),
}

/// Something of ours in the keyring.
struct Item {
    path: OwnedObjectPath,
    device: String,
    locked: bool,
}

/// How the wait for the window of the keyring ended.
enum End {
    Closed,
    /// The keyring was opened in another way.
    NotNeeded,
    Late,
    /// The daemon stops.
    Stops,
    Failed(anyhow::Error),
}

/// What became of the wish to delete a key.
#[derive(PartialEq)]
enum Deleted {
    Gone,
    /// The keyring is locked, or wants to ask its owner first.
    NotNow,
}

impl Keyring {
    /// Tells `changes` when something is different in here.
    pub(crate) fn new(
        identities: Arc<DeviceIdentityRegistry>,
        changes: broadcast::Sender<()>,
    ) -> Self {
        let held = Held {
            owed: identities.owed().len(),
            ..Held::default()
        };
        Self {
            held: Mutex::new(held),
            line: tokio::sync::Mutex::default(),
            identities,
            waiting: AtomicUsize::new(0),
            window: Mutex::default(),
            window_limit: WINDOW_LIMIT,
            between_looks: WAIT,
            changes,
        }
    }

    pub(crate) fn seen(&self) -> Seen {
        self.held().seen
    }

    /// How many devices are gone whose key still has to be deleted.
    pub(crate) fn owed(&self) -> usize {
        self.held().owed
    }

    /// How many devices wait for a key until it is open.
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    pub(crate) fn kept(&self, device_key: &str) -> Option<Kept> {
        self.held().keys.get(device_key).cloned()
    }

    /// # Errors
    /// The keyring has something for this device already, and what that is.
    pub(crate) fn has_none(&self, device_key: &str) -> Result<()> {
        self.kept(device_key)
            .map_or(Ok(()), |it| Err(it.in_the_way()))
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Looks after the keyring on this session bus, until it is dropped. Then comes
    /// [`Self::close`].
    pub(crate) async fn watch(&self, bus: Connection) {
        self.line.lock().await.bus = Some(bus.clone());
        loop {
            if let Err(error) = self.watched(&bus).await {
                tracing::warn!(%error, "cannot watch the keyring; trying again");
            }
            self.found(Found::Away);
            tokio::time::sleep(WAIT).await;
        }
    }

    async fn watched(&self, bus: &Connection) -> Result<()> {
        // Before the first look, so that nothing is missed.
        let mut events = pin!(events(bus).await?);
        self.look(true).await;
        loop {
            tokio::select! {
                event = events.next() => {
                    event.context("the session bus says nothing more")?;
                    tokio::time::sleep(SETTLE).await;
                    while let Some(Some(())) = futures::FutureExt::now_or_never(events.next()) {}
                    // Whoever went away is not called back: that would start it again.
                    self.look(false).await;
                }
                () = tokio::time::sleep(LOOK_AGAIN) => {
                    if self.seen() != Seen::Open || self.owed() > 0 {
                        self.look(false).await;
                    }
                }
            }
        }
    }

    /// Lets go of the bus and of the keys.
    pub(crate) async fn close(&self) {
        *self.line.lock().await = Line::default();
        let owed = self.owed();
        *self.held() = Held {
            owed,
            ..Held::default()
        };
    }

    /// Asks the service how things are. `start` may begin one that does not run yet.
    async fn look(&self, start: bool) {
        let mut line = self.line.lock().await;
        self.look_with(&mut line, start).await;
    }

    async fn look_with(&self, line: &mut Line, start: bool) {
        let owed = self.identities.owed();
        let found = match within(line.all(start, &self.identities)).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the keyring does not answer");
                line.session = None;
                Found::Away
            }
        };
        if self.identities.owed() != owed {
            tracing::info!("keys of devices that are gone were deleted from the keyring");
            // The next daemon must not delete a key that such a device is given now.
            if let Err(error) = self.identities.flush().await {
                tracing::warn!(error = %format!("{error:#}"), "cannot save which keys were deleted");
            }
        }
        self.found(found);
    }

    fn found(&self, found: Found) {
        let (seen, keys) = match found {
            Found::Away => (Seen::Away, HashMap::new()),
            Found::Locked => (Seen::Locked, HashMap::new()),
            Found::Open(keys) => (Seen::Open, keys),
        };
        let owed = self.identities.owed().len();
        let mut held = self.held();
        let changed = held.seen != seen
            || held.owed != owed
            || held.keys.len() != keys.len()
            || held.keys.iter().any(|(device, it)| {
                let other = keys.get(device);
                other.is_none_or(|other| !other.is_same(it))
            });
        if held.seen != seen {
            match seen {
                Seen::Open => tracing::info!(keys = keys.len(), "the keyring is open"),
                Seen::Locked => tracing::warn!("the keyring is locked; keys of Fast Pair wait"),
                Seen::Away => tracing::warn!("there is no keyring; keys of Fast Pair wait"),
            }
        }
        held.seen = seen;
        held.keys = keys;
        held.owed = owed;
        drop(held);
        if changed {
            let _ = self.changes.send(());
        }
    }

    /// Returns when a key can be saved, and until `end` says by `waits` that it cannot.
    ///
    /// # Errors
    /// It could not until `end`: [`Trouble::KeyringLocked`] or [`Trouble::KeyringAway`]. Or it
    /// could, and did not say so in time: [`Trouble::NotJustPaired`].
    pub(crate) async fn opened(&self, end: Instant, waits: impl Fn()) -> Result<()> {
        let mut waiting = None;
        loop {
            // Somebody else may be talking to the keyring, and that counts too.
            let looked = tokio::time::timeout_at(end, self.look(false)).await;
            let in_time = looked.is_ok() && Instant::now() < end;
            let why = match self.seen() {
                Seen::Open if in_time => return Ok(()),
                Seen::Open => Trouble::NotJustPaired,
                Seen::Locked => Trouble::KeyringLocked,
                Seen::Away => Trouble::KeyringAway,
            };
            waiting.get_or_insert_with(|| Waiting::begins(self));
            waits();
            if !in_time {
                return Err(say(
                    why,
                    "the keyring cannot take a key of Fast Pair in time",
                ));
            }
            let next = end.min(Instant::now() + self.between_looks);
            tokio::select! {
                () = tokio::time::sleep_until(next) => {}
                // There may be less time left than until the next look.
                () = self.is_open() => {}
            }
        }
    }

    /// Lets its owner open it, in a window of its own. Returns when it is open. There is one
    /// window at a time, and whoever comes while it is there waits for that one. When the daemon
    /// is `stopping`, the window goes: nobody would be there who knows of it.
    ///
    /// # Errors
    /// It is not open, and why.
    pub(crate) async fn open(&self, stopping: &Stopping) -> Answer<(), NotOpened> {
        let (mine, mut told) = {
            let mut window = self.the_window();
            match window.clone().filter(|it| it.has_changed().is_ok()) {
                Some(theirs) => (None, theirs),
                None => {
                    let (tell, told) = watch::channel(None);
                    *window = Some(told.clone());
                    (Some(tell), told)
                }
            }
        };
        if let Some(tell) = mine {
            let answer = self.ask_its_owner(stopping).await;
            tell.send_replace(Some(answer.clone()));
            return answer;
        }
        let answer = told.wait_for(Option::is_some).await;
        let answer = answer.ok().and_then(|it| it.clone());
        // Whoever had asked for the window is gone, and so is the daemon.
        answer.unwrap_or(Err(Refused::Unknown(Unknown::Unconfirmed)))
    }

    /// Returns when there is no window that the daemon has asked for.
    pub(crate) async fn has_no_window(&self) {
        let window = self.the_window().clone();
        if let Some(mut told) = window {
            while told.changed().await.is_ok() {}
        }
    }

    fn the_window(&self) -> MutexGuard<'_, Option<Window>> {
        self.window.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn ask_its_owner(&self, stopping: &Stopping) -> Answer<(), NotOpened> {
        let asked = stopping.unless(async {
            let mut line = self.line.lock().await;
            let asked = within(line.unlock()).await;
            // It may be open already, or away since the last look.
            self.look_with(&mut line, false).await;
            asked
        });
        let window = match asked.await {
            None => return Err(Refused::Unknown(Unknown::Unconfirmed)),
            Some(Ok(window)) => window,
            Some(Err(_)) if self.seen() == Seen::Away => {
                return Err(Refused::Said(NotOpened::Away));
            }
            Some(Err(error)) => return Err(refusal(error)),
        };
        let mut why = NotOpened::Dismissed;
        if let Some((session, prompt)) = window {
            tracing::info!("the keyring asks its owner for the password");
            let ended = tokio::select! {
                biased;
                () = stopping.begun() => End::Stops,
                ended = session.shows(&prompt) => ended.map_or_else(End::Failed, |()| End::Closed),
                () = self.is_open() => End::NotNeeded,
                () = tokio::time::sleep(self.window_limit) => End::Late,
            };
            if !matches!(ended, End::Closed) {
                session.dismiss(&prompt).await;
            }
            if let End::Stops = ended {
                return Err(Refused::Unknown(Unknown::Unconfirmed));
            }
            self.look(false).await;
            let same = {
                let line = self.line.lock().await;
                let now = line.session.as_ref();
                now.is_some_and(|it| it.owner == session.owner)
            };
            match ended {
                // The window went with the one that it belonged to.
                _ if !same => why = NotOpened::Away,
                End::Late => why = NotOpened::Late,
                End::Failed(error) if self.seen() == Seen::Locked => {
                    tracing::warn!(error = %format!("{error:#}"), "the window of the keyring did not come");
                    return Err(refusal(error));
                }
                _ => {}
            }
        }
        let why = match self.seen() {
            Seen::Open => return Ok(()),
            Seen::Away => NotOpened::Away,
            Seen::Locked => why,
        };
        tracing::info!(?why, "the keyring was not opened");
        Err(Refused::Said(why))
    }

    /// Returns when it is open, as the daemon learns it by itself.
    async fn is_open(&self) {
        let mut changes = self.changes.subscribe();
        while self.seen() != Seen::Open {
            if let Err(broadcast::error::RecvError::Closed) = changes.recv().await {
                return std::future::pending().await;
            }
        }
    }

    /// # Errors
    /// The key is not there, as far as is known. An old one of this device may be.
    pub(crate) async fn save(&self, device_key: &str, key: AccountKey) -> Result<()> {
        ensure!(
            key.reveal_secret()[0] == KEY_TYPE,
            "this is no account key of Fast Pair"
        );
        let mut line = self.line.lock().await;
        let saved = within(line.create(device_key, &key)).await;
        if let Err(error) = saved {
            self.look_with(&mut line, false).await;
            return Err(error.context("save a key of Fast Pair in the keyring"));
        }
        let mut held = self.held();
        let key = Kept::Key(Arc::new(key));
        held.keys.insert(device_key.to_owned(), key);
        drop(held);
        let _ = self.changes.send(());
        Ok(())
    }

    /// Deletes the key of a device that goes. If the keyring cannot be asked, or does not do it,
    /// the key is owed: it is deleted as soon as that can be, also by the next daemon.
    ///
    /// # Errors
    /// It was not deleted, and that it is owed could not be saved. Nothing has changed.
    pub(crate) async fn forget(&self, device_key: &str) -> Result<()> {
        let mut line = self.line.lock().await;
        let deleted = within(line.delete(device_key)).await;
        if let Err(error) = &deleted {
            tracing::debug!(error = %format!("{error:#}"), "the keyring was not asked for a key");
        }
        if !deleted.is_ok_and(|it| it == Deleted::Gone) {
            self.identities.owe(device_key);
            if let Err(error) = self.identities.flush().await {
                self.identities.owe_no_more(device_key);
                return Err(error.context("save that a key has to be deleted from the keyring"));
            }
            tracing::info!(%device_key, "if the keyring has a key of this device, it is deleted later");
        }
        let owed = self.identities.owed().len();
        let mut held = self.held();
        let had = held.keys.remove(device_key).is_some();
        let changed = had || held.owed != owed;
        held.owed = owed;
        drop(held);
        if changed {
            let _ = self.changes.send(());
        }
        Ok(())
    }
}

/// Something has happened with the keyring, or with who runs it.
async fn events(bus: &Connection) -> Result<impl Stream<Item = ()> + use<>> {
    // Anybody can send such a signal. It only makes the daemon look.
    let inside = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .path_namespace(ROOT)
        .build()?;
    let owner = owners(bus).await?;
    let inside = MessageStream::for_match_rule(inside, bus, None).await?;
    Ok(stream::select(owner, inside.map(drop)))
}

/// Somebody runs the keyring, or does not any more.
async fn owners(bus: &Connection) -> Result<impl Stream<Item = ()> + use<>> {
    let owner = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, SERVICE)
        .build()?;
    Ok(MessageStream::for_match_rule(owner, bus, None)
        .await?
        .map(drop))
}

async fn within<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(LIMIT, work)
        .await
        .context("the keyring takes too long")?
}

fn attributes(device_key: Option<&str>) -> HashMap<&str, &str> {
    let device = device_key.map(|key| (DEVICE, key));
    [Some(SCHEMA), device].into_iter().flatten().collect()
}

/// How it went wrong. What the keyring says itself is not kept, not even the name of its error.
fn went_wrong(method: &str, error: &zbus::Error) -> anyhow::Error {
    let how = match error {
        zbus::Error::MethodError(name, ..) => match name.as_str() {
            IS_LOCKED => return say(Trouble::KeyringLocked, "the keyring is locked"),
            "org.freedesktop.DBus.Error.NoReply"
            | "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner" => "went away",
            "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownMethod" => "has no such thing",
            _ => "refused",
        },
        _ => "could not be reached",
    };
    anyhow!("{method}: the keyring {how}")
}

impl Line {
    /// The service, if there is one.
    async fn service(&mut self, start: bool) -> Result<Option<Session>> {
        // Not connected yet: nobody is there.
        let Some(bus) = self.bus.clone() else {
            return Ok(None);
        };
        let names = zbus::fdo::DBusProxy::new(&bus).await?;
        if start {
            // Fails if nobody has installed one, and then there is no owner either.
            let _ = names.start_service_by_name(SERVICE.try_into()?, 0).await;
        }
        let owner = match names.get_name_owner(SERVICE.try_into()?).await {
            Ok(owner) => owner.to_string(),
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => {
                self.session = None;
                self.put_off = None;
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(session) = self.session.as_ref().filter(|it| it.owner == owner) {
            return Ok(Some(session.clone()));
        }
        let mut session = Session {
            bus,
            owner,
            path: NONE.try_into()?,
        };
        let plain = &("plain", Variant::from(""));
        let opened = session.call(ROOT, SERVICE_INTERFACE, "OpenSession", plain);
        let (_, path): (OwnedVariant, OwnedObjectPath) = opened.await?;
        session.path = path;
        self.put_off = None;
        self.session = Some(session.clone());
        Ok(Some(session))
    }

    async fn needed(&mut self) -> Result<Session> {
        let session = self.service(false).await?;
        session.ok_or_else(|| say(Trouble::KeyringAway, "there is no keyring"))
    }

    async fn all(&mut self, start: bool, identities: &DeviceIdentityRegistry) -> Result<Found> {
        let Some(session) = self.service(start).await? else {
            return Ok(Found::Away);
        };
        let Some(collection) = session.collection().await? else {
            return Ok(Found::Away);
        };
        if session.is_locked(&collection).await? {
            return Ok(Found::Locked);
        }
        let now = Instant::now();
        let owed = identities.owed();
        if !owed.is_empty() && self.put_off.is_none_or(|until| until <= now) {
            self.put_off = None;
            for device in &owed {
                if session.delete(&collection, device).await? == Deleted::Gone {
                    identities.owe_no_more(device);
                } else {
                    self.put_off = Some(now + LOOK_AGAIN);
                }
            }
        }
        let mut keys = session.keys(&collection).await?;
        // Nobody uses one of these, and no other one takes its place.
        for device in identities.owed() {
            if let Some(kept) = keys.get_mut(&device) {
                *kept = Kept::Locked;
            }
        }
        Ok(Found::Open(keys))
    }

    /// The window that opens it, which is not there yet. `None`: it is open.
    async fn unlock(&mut self) -> Result<Option<(Session, OwnedObjectPath)>> {
        let away = || say(NotOpened::Away, "there is no keyring");
        let session = self.service(false).await?.ok_or_else(away)?;
        let collection = session.collection().await?.ok_or_else(away)?;
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = session
            .call(ROOT, SERVICE_INTERFACE, "Unlock", &(vec![&collection],))
            .await?;
        Ok((prompt.as_str() != NONE).then_some((session, prompt)))
    }

    async fn create(&mut self, device_key: &str, key: &AccountKey) -> Result<()> {
        self.needed().await?.create(device_key, key).await
    }

    async fn delete(&mut self, device_key: &str) -> Result<Deleted> {
        let session = self.needed().await?;
        let Some(collection) = session.collection().await? else {
            return Ok(Deleted::NotNow);
        };
        // Then it may not even know what it has.
        if session.is_locked(&collection).await? {
            return Ok(Deleted::NotNow);
        }
        session.delete(&collection, device_key).await
    }
}

impl Session {
    async fn call<B, R>(&self, path: &str, interface: &str, method: &str, body: &B) -> Result<R>
    where
        B: serde::Serialize + zbus::DynamicType + Sync,
        R: for<'d> zbus::wire::DynamicDeserialize<'d>,
    {
        let called = self
            .bus
            .call_method(
                Some(self.owner.as_str()),
                path,
                Some(interface),
                method,
                body,
            )
            .await;
        let reply = called.map_err(|error| went_wrong(method, &error))?;
        let value = reply.body().deserialize();
        value.map_err(|_| anyhow!("the answer of the keyring to {method} is not what it should be"))
    }

    async fn property(&self, path: &str, interface: &str, name: &str) -> Result<OwnedVariant> {
        let properties = "org.freedesktop.DBus.Properties";
        self.call(path, properties, "Get", &(interface, name)).await
    }

    /// Where new secrets go. `None`: the keyring has no place for them, or not yet.
    async fn collection(&self) -> Result<Option<OwnedObjectPath>> {
        let alias = &("default",);
        let path: OwnedObjectPath = self
            .call(ROOT, SERVICE_INTERFACE, "ReadAlias", alias)
            .await?;
        Ok((path.as_str() != NONE).then_some(path))
    }

    async fn is_locked(&self, collection: &OwnedObjectPath) -> Result<bool> {
        let locked = self.property(collection.as_str(), COLLECTION_INTERFACE, "Locked");
        bool::try_from(locked.await?).context("read whether the keyring is locked")
    }

    /// What this collection has of ours, of one device or of all.
    async fn search(
        &self,
        collection: &OwnedObjectPath,
        device_key: Option<&str>,
    ) -> Result<Vec<Item>> {
        let body = &(attributes(device_key),);
        let found: Vec<OwnedObjectPath> = self
            .call(
                collection.as_str(),
                COLLECTION_INTERFACE,
                "SearchItems",
                body,
            )
            .await?;
        let mut items = Vec::new();
        for path in found {
            let attributes = self.property(path.as_str(), ITEM_INTERFACE, "Attributes");
            let attributes: HashMap<String, String> = attributes
                .await?
                .try_into()
                .map_err(|_| anyhow!("the attributes of a key in the keyring are no text"))?;
            let ours = attributes.get(SCHEMA.0).is_some_and(|it| it == SCHEMA.1);
            let device = attributes.get(DEVICE).filter(|_| ours);
            let device = device.filter(|it| device_key.is_none_or(|asked| asked == *it));
            let Some(device) = device else {
                tracing::warn!("the keyring found something that was not asked for");
                continue;
            };
            let locked = self.property(path.as_str(), ITEM_INTERFACE, "Locked");
            let locked = bool::try_from(locked.await?);
            items.push(Item {
                device: device.clone(),
                locked: locked.context("read whether a key is locked")?,
                path,
            });
        }
        Ok(items)
    }

    async fn keys(&self, collection: &OwnedObjectPath) -> Result<HashMap<String, Kept>> {
        let mut keys = HashMap::new();
        let mut alone = HashMap::<String, OwnedObjectPath>::new();
        for Item {
            path,
            device,
            locked,
        } in self.search(collection, None).await?
        {
            if keys.contains_key(&device) || alone.remove(&device).is_some() {
                tracing::warn!(%device, "the keyring has several keys of a device; none is used");
                keys.insert(device, Kept::Several);
            } else if locked {
                tracing::warn!(%device, "a key in the open keyring is locked");
                keys.insert(device, Kept::Locked);
            } else {
                alone.insert(device, path);
            }
        }
        let mut secrets = self.secrets(&alone).await?;
        for (device, path) in alone {
            match secrets.remove(&path) {
                Some(key) => {
                    keys.insert(device, Kept::Key(Arc::new(key)));
                }
                None => tracing::warn!("the keyring has something of ours that is no account key"),
            }
        }
        Ok(keys)
    }

    /// Those that are account keys.
    async fn secrets(
        &self,
        items: &HashMap<String, OwnedObjectPath>,
    ) -> Result<HashMap<OwnedObjectPath, AccountKey>> {
        if items.is_empty() {
            return Ok(HashMap::new());
        }
        let items: Vec<_> = items.values().collect();
        let body = &(items, &self.path);
        let secrets: HashMap<OwnedObjectPath, OnTheBus> = self
            .call(ROOT, SERVICE_INTERFACE, "GetSecrets", body)
            .await?;
        // At once: from here on nothing can print one, and each is wiped when it goes.
        let secrets = secrets.into_iter().filter_map(|(path, secret)| {
            let value = Secret::new(secret.2);
            let key = <[u8; 16]>::try_from(value.reveal_secret().as_slice());
            let key = Secret::new(key.ok()?);
            (key.reveal_secret()[0] == KEY_TYPE).then_some((path, key))
        });
        Ok(secrets.collect())
    }

    async fn create(&self, device_key: &str, key: &AccountKey) -> Result<()> {
        let collection = self.collection().await?;
        let collection =
            collection.ok_or_else(|| say(Trouble::KeyringAway, "the keyring has no place"))?;
        let properties: HashMap<&str, Variant<'_>> = [
            (
                "org.freedesktop.Secret.Item.Label",
                Variant::from("Fast Pair key of a Bluetooth device"),
            ),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Variant::from(attributes(Some(device_key))),
            ),
        ]
        .into();
        let none: &[u8] = &[];
        let secret = (
            &self.path,
            none,
            key.reveal_secret().as_slice(),
            "application/octet-stream",
        );
        // `true`: in place of the one with the same attributes.
        let body = &(properties, secret, true);
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = self
            .call(
                collection.as_str(),
                COLLECTION_INTERFACE,
                "CreateItem",
                body,
            )
            .await?;
        self.unasked(&prompt).await
    }

    async fn delete(&self, collection: &OwnedObjectPath, device_key: &str) -> Result<Deleted> {
        let mut deleted = Deleted::Gone;
        for item in self.search(collection, Some(device_key)).await? {
            if item.locked {
                deleted = Deleted::NotNow;
                continue;
            }
            let prompt: OwnedObjectPath = self
                .call(item.path.as_str(), ITEM_INTERFACE, "Delete", &())
                .await?;
            if self.unasked(&prompt).await.is_err() {
                deleted = Deleted::NotNow;
            }
        }
        Ok(deleted)
    }

    /// Shows this window, and returns when it is closed. Whether the keyring is open then, it
    /// says itself. Nothing is left of the window then.
    async fn shows(&self, prompt: &ObjectPath<'_>) -> Result<()> {
        let completed = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(self.owner.as_str())
            .interface(PROMPT_INTERFACE)
            .member("Completed")
            .path(prompt.as_str())
            .build()?;
        // Before the window comes, so that its end is not missed.
        let mut completed = MessageStream::for_match_rule(completed, &self.bus, None).await?;
        let mut owners = pin!(owners(&self.bus).await?);
        // No window of ours that it would belong to.
        let shown = self.call::<_, ()>(prompt.as_str(), PROMPT_INTERFACE, "Prompt", &("",));
        within(shown).await?;
        tokio::select! {
            _ = completed.next() => {}
            _ = owners.next() => {}
        }
        Ok(())
    }

    async fn dismiss(&self, prompt: &ObjectPath<'_>) {
        let dismissed = self.call::<_, ()>(prompt.as_str(), PROMPT_INTERFACE, "Dismiss", &());
        if let Err(error) = within(dismissed).await {
            tracing::debug!(error = %format!("{error:#}"), "a window of the keyring may be left");
        }
    }

    /// The keyring wants to ask its owner first. Nobody has asked for a window.
    async fn unasked(&self, prompt: &ObjectPath<'_>) -> Result<()> {
        if prompt.as_str() == NONE {
            return Ok(());
        }
        self.dismiss(prompt).await;
        Err(say(
            Trouble::KeyringLocked,
            "the keyring wants to ask its owner first",
        ))
    }
}

#[cfg(test)]
pub(crate) mod made_up;
#[cfg(test)]
mod tests;
