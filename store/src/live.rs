//! The open database, and reading from it. Reads never pass the writer.
use crate::{
    config::StoreConfig,
    engine::{self, Connection},
    error::{EngineError, ReadError, Unavailable, Why},
    faults::Fault,
    files::Layout,
    guard::{self, Allowed},
    session::Opened,
    statement::{Row, Statement},
    turns,
};
use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use store_logic::lifecycle::Waiting;

pub(crate) struct Live {
    // Dropped in this order: connections, then the database and its lock.
    idle: Mutex<Vec<Connection>>,
    active: Mutex<Vec<Connection>>,
    closing: AtomicBool,
    config: StoreConfig,
    layout: Layout,
    pub(crate) opened: Opened,
}

/// A lock whose holder panicked still guards sound data here: every change
/// under it is a single push, removal or assignment.
pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a reader must find before it reads another namespace's tables.
pub(crate) struct Expected<'a> {
    pub(crate) name: &'a str,
    pub(crate) identity: &'a str,
    pub(crate) versions: &'a std::ops::RangeInclusive<u32>,
}

/// A failed read, and whether the file must be checked because of it.
pub(crate) struct Unread {
    pub(crate) error: ReadError,
    pub(crate) damage: Option<String>,
    stale: bool,
}

impl From<ReadError> for Unread {
    fn from(error: ReadError) -> Self {
        Self {
            error,
            damage: None,
            stale: false,
        }
    }
}

impl From<EngineError> for Unread {
    fn from(error: EngineError) -> Self {
        let damage = match &error {
            EngineError::Unreadable(message) => Some(message.clone()),
            _ => None,
        };
        Self {
            stale: error == EngineError::SchemaChanged,
            error: error.into(),
            damage,
        }
    }
}

impl Live {
    pub(crate) fn new(opened: Opened, config: StoreConfig, layout: Layout) -> Self {
        Self {
            idle: Mutex::default(),
            active: Mutex::default(),
            closing: AtomicBool::new(false),
            config,
            layout,
            opened,
        }
    }

    fn check_open(&self) -> Result<(), ReadError> {
        if self.closing.load(Ordering::Acquire) {
            return Err(Unavailable {
                why: Why::Waiting(Waiting::Reopening),
                detail: "the database is being closed".into(),
            }
            .into());
        }
        Ok(())
    }

    /// Run the statements against one consistent state of one namespace.
    pub(crate) fn read(
        &self,
        namespace: &str,
        expected: Option<Expected<'_>>,
        statements: &[Statement],
    ) -> Result<Vec<Vec<Row>>, Unread> {
        for statement in statements {
            guard::check(&statement.sql, namespace, Allowed::Read)
                .map_err(ReadError::NotAllowed)?;
        }
        self.check_open()?;
        self.config.faults.fail(Fault::Read)?;
        // Until the connection is idle again or gone.
        let _reading = turns::reading(&self.layout, self.config.read_limit)?;
        let connection = match locked(&self.idle).pop() {
            Some(connection) => connection,
            None => {
                let connection = self.opened.database.connect()?;
                engine::configure_reader(
                    &connection,
                    self.config.busy_wait.min(self.config.read_limit),
                    self.config.cache_kib,
                )?;
                connection
            }
        };
        locked(&self.active).push(connection.clone());
        let deadline = Instant::now() + self.config.read_limit;
        let mut result = self.read_on(&connection, expected.as_ref(), statements, deadline);
        // The engine cannot learn about another process's new tables inside a
        // transaction. Outside of one, any statement makes it look.
        for _ in 0..3 {
            if !matches!(&result, Err(unread) if unread.stale) {
                break;
            }
            result = engine::run(&connection, engine::LOOK, &[], Some(deadline))
                .map_err(Unread::from)
                .and_then(|_| self.read_on(&connection, expected.as_ref(), statements, deadline));
        }
        locked(&self.active).retain(|other| !Arc::ptr_eq(other, &connection));
        // A connection that could not finish its transaction is not reused.
        if result.is_ok() && !engine::in_transaction(&connection) {
            let mut idle = locked(&self.idle);
            if idle.len() < 2 {
                idle.push(connection);
            }
        }
        result
    }

    fn read_on(
        &self,
        connection: &Connection,
        expected: Option<&Expected<'_>>,
        statements: &[Statement],
        deadline: Instant,
    ) -> Result<Vec<Vec<Row>>, Unread> {
        let whole = expected.is_some() || statements.len() > 1;
        if whole {
            engine::run(connection, "BEGIN", &[], Some(deadline))?;
        }
        let mut results = Vec::with_capacity(statements.len());
        let mut body = || -> Result<(), Unread> {
            if let Some(expected) = expected {
                recognise(connection, expected)?;
            }
            for statement in statements {
                self.check_open()?;
                let output = engine::run(
                    connection,
                    &statement.sql,
                    &statement.values,
                    Some(deadline),
                )?;
                results.push(output.rows.into_iter().map(Row).collect());
            }
            Ok(())
        };
        let done = body();
        if whole {
            engine::run(connection, "ROLLBACK", &[], None)?;
        }
        done.map(|()| results)
    }

    /// Stop every read. Returns once nobody but the caller holds the database.
    pub(crate) fn close(self: Arc<Self>) {
        self.closing.store(true, Ordering::Release);
        let mut waited = Duration::ZERO;
        while Arc::strong_count(&self) > 1 {
            for connection in locked(&self.active).iter() {
                connection.interrupt();
            }
            std::thread::sleep(Duration::from_millis(5));
            waited += Duration::from_millis(5);
            if waited.as_millis().is_multiple_of(5000) {
                tracing::warn!(
                    ?waited,
                    "waiting for reads to stop before closing the database"
                );
            }
        }
    }

    /// A separate connection that `close` can interrupt, for a snapshot.
    pub(crate) fn with_connection<T>(
        &self,
        body: impl FnOnce(&Connection) -> T,
    ) -> Result<T, EngineError> {
        let _reading = turns::reading(&self.layout, self.config.busy_wait)?;
        let connection = self.opened.database.connect()?;
        connection.set_busy_timeout(self.config.busy_wait);
        locked(&self.active).push(connection.clone());
        let result = body(&connection);
        locked(&self.active).retain(|other| !Arc::ptr_eq(other, &connection));
        Ok(result)
    }
}

fn recognise(connection: &Connection, expected: &Expected<'_>) -> Result<(), Unread> {
    let output = engine::run(
        connection,
        "SELECT identity, version FROM store__namespaces WHERE name=?1",
        &[expected.name.into()],
        None,
    )?;
    let row = output.rows.into_iter().next().map(Row);
    let found = row
        .as_ref()
        .and_then(|row| Some((row.text(0)?, row.integer(1)?)));
    match found {
        Some((identity, version)) if identity == expected.identity => {
            match u32::try_from(version) {
                Ok(version) if expected.versions.contains(&version) => Ok(()),
                other => Err(ReadError::SchemaVersion {
                    found: other.unwrap_or(0),
                }
                .into()),
            }
        }
        _ => Err(ReadError::NoSuchNamespace(expected.name.to_owned()).into()),
    }
}
