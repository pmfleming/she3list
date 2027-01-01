//! The account keys of Fast Pair, in the Secret Service of the session: what the system calls
//! its keyring.
//!
//! The daemon keeps them nowhere else, neither in a file nor in the database. While the
//! keyring is open, it has a copy of its own keys in memory; when the keyring is locked or
//! goes away, that copy goes too.
//!
//! It never asks the keyring to open itself: that puts a window on the screen, and nobody has
//! asked for one. It says that the keyring is locked, and waits.
//!
//! On the way through the session bus a key is not encrypted. Whoever can listen there is the
//! same user, and can ask the keyring as well.
use std::{
    collections::{HashMap, HashSet},
    pin::pin,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use bt_api::{model::Keyring as Seen, refusals::Trouble};
use futures::{Stream, StreamExt, stream};
use shelllist_daemon_core::socket::Secret;
use shelllist_daemon_tokio::frames::say;
use tokio::{sync::broadcast, time::Instant};
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Variant,
    message::Type as MessageType,
};

const SERVICE: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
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

/// The first byte is always [`KEY_TYPE`].
pub(crate) type AccountKey = Secret<[u8; 16]>;
pub(crate) const KEY_TYPE: u8 = 0x04;

/// A secret as the service has it: the session, parameters of its encryption, the secret, and
/// what kind of text it is.
type OnTheBus = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// One for the whole daemon, whatever becomes of BlueZ. Until [`Self::watch`] runs, it is away.
pub(crate) struct Keyring {
    held: Mutex<Held>,
    /// Whoever has this talks to the service.
    line: tokio::sync::Mutex<Line>,
    changes: broadcast::Sender<()>,
}

#[derive(Default)]
struct Held {
    seen: Seen,
    keys: HashMap<String, Arc<AccountKey>>,
    /// The devices that had a key in this run, also when the keyring is not open now.
    known: HashSet<String>,
}

#[derive(Default)]
struct Line {
    bus: Option<Connection>,
    session: Option<Session>,
    /// Devices that were forgotten while nobody could say whether there is a key. It is
    /// deleted as soon as the keyring can be asked.
    owed: HashSet<String>,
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
    Open(HashMap<String, Arc<AccountKey>>),
}

/// What became of the wish to delete a key.
enum Deleted {
    Gone,
    Locked,
}

impl Default for Keyring {
    fn default() -> Self {
        Self::new(broadcast::channel(1).0)
    }
}

impl Keyring {
    /// Tells `changes` when something is different in here.
    pub(crate) fn new(changes: broadcast::Sender<()>) -> Self {
        Self {
            held: Mutex::default(),
            line: tokio::sync::Mutex::default(),
            changes,
        }
    }

    pub(crate) fn seen(&self) -> Seen {
        self.held().seen
    }

    pub(crate) fn key(&self, device_key: &str) -> Option<Arc<AccountKey>> {
        self.held().keys.get(device_key).cloned()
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
                () = tokio::time::sleep(LOOK_AGAIN) => if self.seen() != Seen::Open {
                    self.look(false).await;
                },
            }
        }
    }

    /// Lets go of the bus and of the keys.
    pub(crate) async fn close(&self) {
        *self.line.lock().await = Line::default();
        *self.held() = Held::default();
    }

    /// Asks the service how things are. `start` may begin one that does not run yet.
    async fn look(&self, start: bool) {
        let mut line = self.line.lock().await;
        self.look_with(&mut line, start).await;
    }

    async fn look_with(&self, line: &mut Line, start: bool) {
        let found = match within(line.all(start)).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the keyring does not answer");
                line.session = None;
                Found::Away
            }
        };
        self.found(found);
    }

    fn found(&self, found: Found) {
        let (seen, keys) = match found {
            Found::Away => (Seen::Away, HashMap::new()),
            Found::Locked => (Seen::Locked, HashMap::new()),
            Found::Open(keys) => (Seen::Open, keys),
        };
        let mut held = self.held();
        let changed = held.seen != seen
            || held.keys.len() != keys.len()
            || held.keys.iter().any(|(device, key)| {
                let other = keys.get(device);
                other.is_none_or(|other| other.reveal_secret() != key.reveal_secret())
            });
        if held.seen != seen {
            match seen {
                Seen::Open => tracing::info!(keys = keys.len(), "the keyring is open"),
                Seen::Locked => tracing::warn!("the keyring is locked; keys of Fast Pair wait"),
                Seen::Away => tracing::warn!("there is no keyring; keys of Fast Pair wait"),
            }
        }
        held.known.extend(keys.keys().cloned());
        held.seen = seen;
        held.keys = keys;
        drop(held);
        if changed {
            let _ = self.changes.send(());
        }
    }

    /// Returns when a key can be saved, and until `end` says by `waits` that it cannot.
    ///
    /// # Errors
    /// It could not until `end`: [`Trouble::KeyringLocked`] or [`Trouble::KeyringAway`].
    pub(crate) async fn opened(&self, end: Instant, waits: impl Fn()) -> Result<()> {
        loop {
            self.look(false).await;
            let why = match self.seen() {
                Seen::Open => return Ok(()),
                Seen::Locked => Trouble::KeyringLocked,
                Seen::Away => Trouble::KeyringAway,
            };
            waits();
            if Instant::now() >= end {
                return Err(say(why, "the keyring cannot take a key of Fast Pair"));
            }
            tokio::time::sleep_until(end.min(Instant::now() + WAIT)).await;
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
        line.owed.remove(device_key);
        let mut held = self.held();
        held.known.insert(device_key.to_owned());
        held.keys.insert(device_key.to_owned(), Arc::new(key));
        drop(held);
        let _ = self.changes.send(());
        Ok(())
    }

    /// Deletes the key of a device, if there is one.
    ///
    /// # Errors
    /// There is one, and the keyring cannot delete it now. Nothing has changed.
    pub(crate) async fn forget(&self, device_key: &str) -> Result<()> {
        let mut line = self.line.lock().await;
        match within(line.delete(device_key)).await {
            Ok(Deleted::Gone) => {
                line.owed.remove(device_key);
            }
            Ok(Deleted::Locked) => {
                return Err(say(
                    Trouble::KeyringLocked,
                    "the keyring is locked, and has a key of this device",
                ));
            }
            Err(error) if self.held().known.contains(device_key) => {
                tracing::warn!(error = %format!("{error:#}"), "cannot delete a key of Fast Pair");
                return Err(say(
                    Trouble::KeyringAway,
                    "the keyring does not answer, and had a key of this device",
                ));
            }
            // Most devices have none, and then the keyring has nothing to do with it.
            Err(error) => {
                tracing::debug!(%error, "if the keyring has a key of this device, it goes later");
                line.owed.insert(device_key.to_owned());
            }
        }
        let mut held = self.held();
        held.known.remove(device_key);
        let had = held.keys.remove(device_key).is_some();
        drop(held);
        if had {
            let _ = self.changes.send(());
        }
        Ok(())
    }
}

/// Something has happened with the keyring, or with who runs it.
async fn events(bus: &Connection) -> Result<impl Stream<Item = ()> + use<>> {
    let owner = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, SERVICE)
        .build()?;
    // Anybody can send such a signal. It only makes the daemon look.
    let inside = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .path_namespace(ROOT)
        .build()?;
    let owner = MessageStream::for_match_rule(owner, bus, None).await?;
    let inside = MessageStream::for_match_rule(inside, bus, None).await?;
    Ok(stream::select(owner.map(drop), inside.map(drop)))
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

impl Line {
    /// The service, if there is one.
    async fn service(&mut self, start: bool) -> Result<Option<Session>> {
        let bus = self.bus.clone().context("not connected yet")?;
        let names = zbus::fdo::DBusProxy::new(&bus).await?;
        if start {
            // Fails if nobody has installed one, and then there is no owner either.
            let _ = names.start_service_by_name(SERVICE.try_into()?, 0).await;
        }
        let owner = match names.get_name_owner(SERVICE.try_into()?).await {
            Ok(owner) => owner.to_string(),
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => {
                self.session = None;
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(session) = self.session.as_ref().filter(|it| it.owner == owner) {
            return Ok(Some(session.clone()));
        }
        let opened = bus
            .call_method(
                Some(owner.as_str()),
                ROOT,
                Some(SERVICE_INTERFACE),
                "OpenSession",
                &("plain", Variant::from("")),
            )
            .await?;
        let (_, path): (OwnedVariant, OwnedObjectPath) = opened.body().deserialize()?;
        let session = Session { bus, owner, path };
        self.session = Some(session.clone());
        Ok(Some(session))
    }

    async fn needed(&mut self) -> Result<Session> {
        let session = self.service(false).await?;
        session.ok_or_else(|| say(Trouble::KeyringAway, "there is no keyring"))
    }

    async fn all(&mut self, start: bool) -> Result<Found> {
        let Some(session) = self.service(start).await? else {
            return Ok(Found::Away);
        };
        let Some(collection) = session.collection().await? else {
            return Ok(Found::Away);
        };
        if session.is_locked(&collection).await? {
            return Ok(Found::Locked);
        }
        for device in self.owed.clone() {
            if matches!(session.delete(&device).await?, Deleted::Gone) {
                self.owed.remove(&device);
            }
        }
        let mut keys = session.keys().await?;
        keys.retain(|device, _| !self.owed.contains(device));
        Ok(Found::Open(keys))
    }

    async fn create(&mut self, device_key: &str, key: &AccountKey) -> Result<()> {
        self.needed().await?.create(device_key, key).await
    }

    async fn delete(&mut self, device_key: &str) -> Result<Deleted> {
        self.needed().await?.delete(device_key).await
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
        let reply = called.map_err(|error| match &error {
            zbus::Error::MethodError(name, ..) if name.as_str() == IS_LOCKED => {
                say(Trouble::KeyringLocked, "the keyring is locked")
            }
            _ => anyhow::Error::new(error).context(format!("{method} of the keyring")),
        })?;
        let value = reply.body().deserialize();
        value.with_context(|| format!("read the answer to {method} of the keyring"))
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

    /// Those that can be read, and those that are locked.
    async fn search(
        &self,
        device_key: Option<&str>,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>)> {
        let body = &(attributes(device_key),);
        self.call(ROOT, SERVICE_INTERFACE, "SearchItems", body)
            .await
    }

    async fn keys(&self) -> Result<HashMap<String, Arc<AccountKey>>> {
        let (items, locked) = self.search(None).await?;
        if !locked.is_empty() {
            tracing::warn!(
                items = locked.len(),
                "some keys of Fast Pair are still locked"
            );
        }
        if items.is_empty() {
            return Ok(HashMap::new());
        }
        let body = &(&items, &self.path);
        let secrets: HashMap<OwnedObjectPath, OnTheBus> = self
            .call(ROOT, SERVICE_INTERFACE, "GetSecrets", body)
            .await?;
        let mut keys = HashMap::new();
        for (item, (_, _, value, _)) in secrets {
            let value = Secret::new(value);
            let attributes = self.property(item.as_str(), ITEM_INTERFACE, "Attributes");
            let attributes: HashMap<String, String> = attributes
                .await?
                .try_into()
                .context("read what a key of the keyring belongs to")?;
            let key = <[u8; 16]>::try_from(value.reveal_secret().as_slice())
                .ok()
                .map(Secret::new)
                .filter(|key| key.reveal_secret()[0] == KEY_TYPE);
            match (attributes.get(DEVICE), key) {
                (Some(device), Some(key)) => {
                    keys.insert(device.clone(), Arc::new(key));
                }
                _ => tracing::warn!("the keyring has something of ours that is no account key"),
            }
        }
        Ok(keys)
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

    async fn delete(&self, device_key: &str) -> Result<Deleted> {
        let (items, locked) = self.search(Some(device_key)).await?;
        if !locked.is_empty() {
            return Ok(Deleted::Locked);
        }
        for item in items {
            let prompt: OwnedObjectPath = self
                .call(item.as_str(), ITEM_INTERFACE, "Delete", &())
                .await?;
            if self.unasked(&prompt).await.is_err() {
                return Ok(Deleted::Locked);
            }
        }
        Ok(Deleted::Gone)
    }

    /// The keyring wants to ask its owner first. Nobody has asked for a window.
    async fn unasked(&self, prompt: &ObjectPath<'_>) -> Result<()> {
        if prompt.as_str() == NONE {
            return Ok(());
        }
        let interface = "org.freedesktop.Secret.Prompt";
        let _ = self
            .call::<_, ()>(prompt.as_str(), interface, "Dismiss", &())
            .await;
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
