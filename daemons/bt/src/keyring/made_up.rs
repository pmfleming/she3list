//! A Secret Service that is made up, for a private bus. It has one collection, and does what
//! a real one does: an item is there once for the same attributes, and what is locked says so.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard},
};

use zbus::{
    Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, connection, fdo,
    message::Header, object_server::SignalEmitter,
};

const ROOT: &str = "/org/freedesktop/secrets";
const COLLECTION: &str = "/org/freedesktop/secrets/collection/made_up";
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
}

#[derive(Default)]
pub struct Kept {
    pub items: BTreeMap<u32, (Attributes, Vec<u8>)>,
    last: u32,
    pub locked: bool,
    /// It has no collection where new secrets go.
    pub homeless: bool,
    /// It wants to ask its owner before it saves or deletes.
    pub asks: bool,
    /// Saving fails in a way that says nothing.
    pub fails: bool,
    /// It answers nobody.
    pub silent: bool,
    sessions: Vec<String>,
    /// What was done, and how often somebody wanted a window.
    pub done: Vec<&'static str>,
}

/// All that it keeps. That outlives the service, as the file of a real one does.
#[derive(Clone, Default)]
pub struct Store(Arc<Mutex<Kept>>);

fn item(number: u32) -> String {
    format!("{COLLECTION}/{number}")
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
        self.kept().put(attributes.collect(), secret.into());
    }

    /// What is kept with this attribute.
    pub fn secrets(&self, name: &str, value: &str) -> Vec<Vec<u8>> {
        let kept = self.kept();
        let items = kept.items.values();
        let fits = items.filter(|it| it.0.get(name).is_some_and(|it| it == value));
        fits.map(|it| it.1.clone()).collect()
    }

    pub fn done(&self, what: &str) -> usize {
        let kept = self.kept();
        kept.done.iter().filter(|it| **it == what).count()
    }

    /// Runs the service, until the connection is closed.
    pub async fn serve(&self, bus: connection::Builder<'_>) -> Connection {
        let connection = bus
            .serve_at(ROOT, Service(self.clone()))
            .serve_at(COLLECTION, Collection(self.clone()))
            .serve_at(PROMPT, Prompt(self.clone()));
        let connection = connection.build().await.unwrap();
        let numbers: Vec<_> = self.kept().items.keys().copied().collect();
        for number in numbers {
            self.show(&connection, number).await;
        }
        connection
            .request_name("org.freedesktop.secrets")
            .await
            .unwrap();
        connection
    }

    async fn show(&self, connection: &Connection, number: u32) {
        let shown = Item(self.clone(), number);
        let _ = connection.object_server().at(item(number), shown).await;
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
    fn put(&mut self, attributes: Attributes, secret: Vec<u8>) -> u32 {
        let same = self.items.iter().find(|(_, it)| it.0 == attributes);
        let number = same.map(|(number, _)| *number).unwrap_or_else(|| {
            self.last += 1;
            self.last
        });
        self.items.insert(number, (attributes, secret));
        number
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

    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        let there = name == "default" && !self.0.kept().homeless;
        path(if there { COLLECTION } else { "/" })
    }

    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let kept = self.0.kept();
        let all = |it: &Attributes| attributes.iter().all(|(a, b)| it.get(a) == Some(b));
        let fits = kept.items.iter().filter(|(_, it)| all(&it.0));
        let fits = fits.map(|(number, _)| path(&item(*number))).collect();
        if kept.locked {
            (vec![], fits)
        } else {
            (fits, vec![])
        }
    }

    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
        #[zbus(header)] caller: Header<'_>,
    ) -> Result<HashMap<OwnedObjectPath, Wire>, Error> {
        let kept = self.0.kept();
        kept.session(&caller)?;
        let read = kept.items.iter().filter(|_| !kept.locked);
        let read = read.map(|(number, it)| (path(&item(*number)), it.1.clone()));
        let read = read.filter(|(path, _)| items.contains(path));
        let secret = |value| (session.clone(), vec![], value, "text/plain".into());
        Ok(read.map(|(path, value)| (path, secret(value))).collect())
    }

    /// Nobody has asked for a window: the daemon never calls this.
    fn unlock(&self, _items: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        self.0.kept().done.push("Unlock");
        (vec![], path(PROMPT))
    }

    #[zbus(signal)]
    async fn collection_changed(
        emitter: &SignalEmitter<'_>,
        collection: OwnedObjectPath,
    ) -> zbus::Result<()>;
}

struct Collection(Store);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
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
        let attributes = attributes.try_clone().map_err(zbus::Error::from)?;
        let attributes = HashMap::<String, String>::try_from(attributes).unwrap();
        let number = {
            let mut kept = self.0.kept();
            kept.session(&caller)?;
            kept.open()?;
            if kept.fails {
                return Err(zbus::Error::Failure("made up".into()).into());
            }
            if kept.asks {
                return Ok((path("/"), path(PROMPT)));
            }
            kept.done.push("CreateItem");
            kept.put(attributes.into_iter().collect(), secret.2)
        };
        self.0.show(connection, number).await;
        Ok((path(&item(number)), path("/")))
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0.kept().locked
    }
}

struct Item(Store, u32);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn delete(&self) -> Result<OwnedObjectPath, Error> {
        let mut kept = self.0.kept();
        kept.open()?;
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
        Ok(item.0.clone().into_iter().collect())
    }
}

struct Prompt(Store);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    fn prompt(&self, _window: &str) {
        self.0.kept().done.push("Prompt");
    }
    fn dismiss(&self) {
        self.0.kept().done.push("Dismiss");
    }
}
