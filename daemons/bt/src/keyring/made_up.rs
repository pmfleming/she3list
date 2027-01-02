//! A Secret Service that is made up, for a private bus. It has two collections, one of them the
//! default, and does what a real one does: an item is there once for the same attributes, and
//! what is locked says so.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use zbus::{
    Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, connection, fdo,
    message::Header, object_server::SignalEmitter,
};

const NAME: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const COLLECTION: &str = "/org/freedesktop/secrets/collection/made_up";
/// Where new secrets do not go.
const OTHER: &str = "/org/freedesktop/secrets/collection/other";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/made_up";

type Attributes = BTreeMap<String, String>;
/// The session, parameters, the secret, and what it is.
type Wire = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.Secret.Error")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    IsLocked(String),
    NoSession(String),
    Repeats(String),
}

pub struct Thing {
    attributes: Attributes,
    secret: Vec<u8>,
    collection: &'static str,
    /// It alone, also while its collection is open.
    locked: bool,
}

/// What its owner does with the window.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Owner {
    /// Nothing.
    #[default]
    IsAway,
    TypesThePassword,
    ClosesTheWindow,
}

#[derive(Default)]
pub struct Kept {
    pub owner: Owner,
    pub items: BTreeMap<u32, Thing>,
    last: u32,
    pub locked: bool,
    /// It has no collection where new secrets go.
    pub homeless: bool,
    /// It wants to ask its owner before it saves or deletes.
    pub asks: bool,
    /// Saving fails in a way that says nothing.
    pub fails: bool,
    /// Saving fails, and the error repeats all that was sent.
    pub repeats: bool,
    /// It answers nobody.
    pub silent: bool,
    /// It says which window would open it only when another one has its place, and has no such
    /// window then.
    pub goes: bool,
    /// It finds nothing while it is locked.
    pub blind: bool,
    /// It saves, and never says so.
    pub mute: bool,
    /// How long it takes to say which collection is the default.
    pub slow: Duration,
    sessions: Vec<String>,
    /// What was done, and how often somebody wanted a window.
    pub done: Vec<&'static str>,
}

/// All that it keeps. That outlives the service, as the file of a real one does.
#[derive(Clone, Default)]
pub struct Store(Arc<Mutex<Kept>>);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn path(text: &str) -> OwnedObjectPath {
    text.to_owned().try_into().unwrap()
}

impl Store {
    pub fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap()
    }

    pub fn put(&self, attributes: &[(&str, &str)], secret: &[u8]) {
        let attributes = attributes.iter().map(|(a, b)| ((*a).into(), (*b).into()));
        self.kept()
            .put(attributes.collect(), secret.into(), COLLECTION);
    }

    /// In the collection that is not the default.
    pub fn put_elsewhere(&self, attributes: &[(&str, &str)], secret: &[u8]) {
        let attributes = attributes.iter().map(|(a, b)| ((*a).into(), (*b).into()));
        self.kept().put(attributes.collect(), secret.into(), OTHER);
    }

    /// Locks or opens only what has this attribute.
    pub fn lock_only(&self, name: &str, value: &str, locked: bool) {
        for it in self.kept().items.values_mut() {
            if it.attributes.get(name).is_some_and(|it| it == value) {
                it.locked = locked;
            }
        }
    }

    /// What is kept with this attribute.
    pub fn secrets(&self, name: &str, value: &str) -> Vec<Vec<u8>> {
        let kept = self.kept();
        let items = kept.items.values();
        let fits = items.filter(|it| it.attributes.get(name).is_some_and(|it| it == value));
        fits.map(|it| it.secret.clone()).collect()
    }

    pub fn done(&self, what: &str) -> usize {
        let kept = self.kept();
        kept.done.iter().filter(|it| **it == what).count()
    }

    /// Runs the service, until the connection is closed. If there is one already, this one takes
    /// its place at once.
    pub async fn serve(&self, bus: connection::Builder<'_>) -> Connection {
        let connection = bus
            .serve_at(ROOT, Service(self.clone()))
            .serve_at(COLLECTION, Collection(self.clone(), COLLECTION))
            .serve_at(OTHER, Collection(self.clone(), OTHER))
            .serve_at(PROMPT, Prompt(self.clone()));
        let connection = connection.build().await.unwrap();
        let numbers: Vec<_> = self.kept().items.keys().copied().collect();
        for number in numbers {
            self.show(&connection, number).await;
        }
        connection.request_name(NAME).await.unwrap();
        connection
    }

    async fn show(&self, connection: &Connection, number: u32) {
        let shown = Item(self.clone(), number);
        let place = self.kept().place(number);
        let _ = connection.object_server().at(place, shown).await;
    }

    /// Its owner opens or locks it, and it says so.
    pub async fn lock(&self, connection: &Connection, locked: bool) {
        self.kept().locked = locked;
        self.say(connection).await;
    }

    pub async fn say(&self, connection: &Connection) {
        let emitter = SignalEmitter::new(connection, ROOT).unwrap();
        let changed = Service::collection_changed(&emitter, path(COLLECTION));
        changed.await.unwrap();
    }
}

impl Kept {
    fn put(&mut self, attributes: Attributes, secret: Vec<u8>, collection: &'static str) -> u32 {
        let mut items = self.items.iter();
        let same = items.find(|(_, it)| it.attributes == attributes && it.collection == collection);
        let number = same.map(|(number, _)| *number).unwrap_or_else(|| {
            self.last += 1;
            self.last
        });
        let thing = Thing {
            attributes,
            secret,
            collection,
            locked: false,
        };
        self.items.insert(number, thing);
        number
    }

    fn place(&self, number: u32) -> OwnedObjectPath {
        path(&format!("{}/{number}", self.items[&number].collection))
    }

    fn is_locked(&self, it: &Thing) -> bool {
        it.locked || self.locked && it.collection == COLLECTION
    }

    /// Those that can be read, and those that are locked.
    fn search(
        &self,
        attributes: &HashMap<String, String>,
        collection: Option<&str>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let fits = self.items.iter().filter(|(_, it)| {
            collection.is_none_or(|only| only == it.collection)
                && (attributes.iter()).all(|(a, b)| it.attributes.get(a) == Some(b))
        });
        let (locked, open): (Vec<_>, Vec<_>) = fits.partition(|(_, it)| self.is_locked(it));
        let places = |of: Vec<(&u32, _)>| of.iter().map(|it| self.place(*it.0)).collect();
        (places(open), places(locked))
    }

    fn open(&self) -> Result<(), Error> {
        if self.locked {
            return Err(Error::IsLocked("made up".into()));
        }
        Ok(())
    }

    fn session(&self, caller: &Header<'_>) -> Result<(), Error> {
        let caller = caller.sender().unwrap().as_str();
        if self.sessions.iter().any(|it| it == caller) {
            return Ok(());
        }
        Err(Error::NoSession("made up".into()))
    }
}

struct Service(Store);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    async fn open_session(
        &self,
        algorithm: &str,
        _input: Variant<'_>,
        #[zbus(header)] caller: Header<'_>,
    ) -> Result<(OwnedVariant, OwnedObjectPath), Error> {
        assert_eq!(algorithm, "plain");
        let silent = {
            let mut kept = self.0.kept();
            kept.done.push("OpenSession");
            kept.silent
        };
        if silent {
            std::future::pending::<()>().await;
        }
        let caller = caller.sender().unwrap().to_string();
        self.0.kept().sessions.push(caller);
        let nothing = Variant::from("").try_into().unwrap();
        Ok((nothing, path("/org/freedesktop/secrets/session/made_up")))
    }

    async fn read_alias(&self, name: &str) -> OwnedObjectPath {
        let slow = self.0.kept().slow;
        tokio::time::sleep(slow).await;
        let there = name == "default" && !self.0.kept().homeless;
        path(if there { COLLECTION } else { "/" })
    }

    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        self.0.kept().search(&attributes, None)
    }

    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
        #[zbus(header)] caller: Header<'_>,
    ) -> Result<HashMap<OwnedObjectPath, Wire>, Error> {
        let kept = self.0.kept();
        kept.session(&caller)?;
        let read = kept.items.iter().filter(|(_, it)| !kept.is_locked(it));
        let read = read.map(|(number, it)| (kept.place(*number), it.secret.clone()));
        let read = read.filter(|(path, _)| items.contains(path));
        let secret = |value| (session.clone(), vec![], value, "text/plain".into());
        Ok(read.map(|(path, value)| (path, secret(value))).collect())
    }

    async fn unlock(
        &self,
        items: Vec<OwnedObjectPath>,
        #[zbus(connection)] connection: &Connection,
    ) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        assert_eq!(items, [path(COLLECTION)]);
        self.0.kept().done.push("Unlock");
        if self.0.kept().goes {
            let server = connection.object_server();
            server.remove::<Prompt, _>(PROMPT).await.unwrap();
            let names = zbus::fdo::DBusProxy::new(connection).await.unwrap();
            let me = connection.unique_name().map(ToString::to_string);
            while me
                == names
                    .get_name_owner(NAME.try_into().unwrap())
                    .await
                    .ok()
                    .map(|it| it.to_string())
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        let kept = self.0.kept();
        if kept.locked {
            (vec![], path(PROMPT))
        } else {
            (items, path("/"))
        }
    }

    #[zbus(signal)]
    async fn collection_changed(
        emitter: &SignalEmitter<'_>,
        collection: OwnedObjectPath,
    ) -> zbus::Result<()>;
}

struct Collection(Store, &'static str);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    fn search_items(&self, attributes: HashMap<String, String>) -> Vec<OwnedObjectPath> {
        let kept = self.0.kept();
        if kept.blind && kept.locked {
            return vec![];
        }
        let (mut all, locked) = kept.search(&attributes, Some(self.1));
        all.extend(locked);
        all
    }

    async fn create_item(
        &self,
        properties: HashMap<String, OwnedVariant>,
        secret: Wire,
        replace: bool,
        #[zbus(header)] caller: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath), Error> {
        assert!(replace);
        let attributes = &properties["org.freedesktop.Secret.Item.Attributes"];
        let attributes = attributes.try_clone()?;
        let attributes = HashMap::<String, String>::try_from(attributes).unwrap();
        let number = {
            let mut kept = self.0.kept();
            kept.session(&caller)?;
            kept.open()?;
            if kept.fails {
                return Err(zbus::Error::Failure("made up".into()).into());
            }
            if kept.repeats {
                let sent = format!("made up: {:?} {}", secret.2, hex(&secret.2));
                return Err(Error::Repeats(sent));
            }
            if kept.asks {
                return Ok((path("/"), path(PROMPT)));
            }
            kept.done.push("CreateItem");
            kept.put(attributes.into_iter().collect(), secret.2, self.1)
        };
        self.0.show(connection, number).await;
        if self.0.kept().mute {
            std::future::pending::<()>().await;
        }
        Ok((self.0.kept().place(number), path("/")))
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.1 == COLLECTION && self.0.kept().locked
    }
}

struct Item(Store, u32);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn delete(&self) -> Result<OwnedObjectPath, Error> {
        let mut kept = self.0.kept();
        if kept.items.get(&self.1).is_some_and(|it| kept.is_locked(it)) {
            return Err(Error::IsLocked("made up".into()));
        }
        if kept.asks {
            return Ok(path(PROMPT));
        }
        kept.done.push("Delete");
        kept.items.remove(&self.1);
        Ok(path("/"))
    }

    #[zbus(property)]
    fn attributes(&self) -> fdo::Result<HashMap<String, String>> {
        let kept = self.0.kept();
        let item = kept.items.get(&self.1);
        let item = item.ok_or_else(|| fdo::Error::UnknownObject("made up".into()))?;
        Ok(item.attributes.clone().into_iter().collect())
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        let kept = self.0.kept();
        kept.items.get(&self.1).is_some_and(|it| kept.is_locked(it))
    }
}

struct Prompt(Store);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(
        &self,
        _window: &str,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), Error> {
        let owner = {
            let mut kept = self.0.kept();
            kept.done.push("Prompt");
            if kept.owner == Owner::TypesThePassword {
                kept.locked = false;
            }
            kept.owner
        };
        if owner != Owner::IsAway {
            let dismissed = owner == Owner::ClosesTheWindow;
            Self::ends(connection, dismissed).await?;
        }
        if owner == Owner::TypesThePassword {
            self.0.say(connection).await;
        }
        Ok(())
    }

    async fn dismiss(&self, #[zbus(connection)] connection: &Connection) -> Result<(), Error> {
        self.0.kept().done.push("Dismiss");
        Ok(Self::ends(connection, true).await?)
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}

impl Prompt {
    async fn ends(connection: &Connection, dismissed: bool) -> zbus::Result<()> {
        let emitter = SignalEmitter::new(connection, PROMPT)?;
        let opened = if dismissed {
            vec![]
        } else {
            vec![path(COLLECTION)]
        };
        Self::completed(&emitter, dismissed, Variant::from(opened)).await
    }
}
