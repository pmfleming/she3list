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
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use store_logic::lifecycle::Waiting;

/// Reads that can run at the same time in one process. More of them wait.
const READERS: usize = 4;

/// All connections of a process: those of the readers, one for snapshots and
/// one that writes. They are made together when the file is opened.
pub(crate) const CONNECTIONS: usize = READERS + 2;

#[derive(Default)]
struct Readers {
    idle: Vec<Connection>,
    /// Thrown away after a failure. Made again when somebody needs one.
    missing: usize,
}

pub(crate) struct Live {
    // Dropped in this order: connections, then the database and its lock.
    readers: Mutex<Readers>,
    returned: Condvar,
    active: Mutex<Vec<Connection>>,
    for_snapshots: Connection,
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
        let damage = error.alarm();
        Self {
            stale: error == EngineError::SchemaChanged,
            error: error.into(),
            damage,
        }
    }
}

/// A reader's connection, which `close` can interrupt. It goes back to the
/// others at the end, unless something is wrong with it.
struct Borrowed<'a> {
    live: &'a Live,
    connection: Connection,
    broken: bool,
}

impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        locked(&self.live.active).retain(|other| !Arc::ptr_eq(other, &self.connection));
        let mut readers = locked(&self.live.readers);
        if self.broken || engine::in_transaction(&self.connection) {
            readers.missing += 1;
        } else {
            readers.idle.push(self.connection.clone());
        }
        drop(readers);
        self.live.returned.notify_one();
    }
}

fn configure(connection: &Connection, config: &StoreConfig) -> Result<(), EngineError> {
    let patience = config.busy_wait.min(config.read_limit);
    engine::configure_reader(connection, patience, config.cache_kib)
}

impl Live {
    pub(crate) fn new(
        mut opened: Opened,
        config: StoreConfig,
        layout: Layout,
    ) -> Result<Self, EngineError> {
        let for_snapshots = opened.connections.pop().ok_or_else(|| {
            EngineError::Other("the database was opened without connections".into())
        })?;
        for_snapshots.set_busy_timeout(config.busy_wait);
        let idle = std::mem::take(&mut opened.connections);
        {
            let _reading = turns::reading(&layout, config.busy_wait)?;
            for connection in &idle {
                configure(connection, &config)?;
            }
        }
        Ok(Self {
            readers: Mutex::new(Readers { idle, missing: 0 }),
            returned: Condvar::new(),
            active: Mutex::default(),
            for_snapshots,
            closing: AtomicBool::new(false),
            config,
            layout,
            opened,
        })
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
        let mut borrowed = self.borrow(self.config.read_limit)?;
        let connection = &borrowed.connection;
        // Until the last statement has ended.
        let _reading = turns::reading(&self.layout, self.config.read_limit)?;
        let deadline = Instant::now() + self.config.read_limit;
        let mut result = self.read_on(connection, expected.as_ref(), statements, deadline);
        // The engine cannot learn about another process's new tables inside a
        // transaction. Outside of one, any statement makes it look.
        for _ in 0..3 {
            if !matches!(&result, Err(unread) if unread.stale) {
                break;
            }
            result = engine::run(connection, engine::LOOK, &[], Some(deadline))
                .map_err(Unread::from)
                .and_then(|_| self.read_on(connection, expected.as_ref(), statements, deadline));
        }
        borrowed.broken = matches!(&result, Err(unread) if unread.damage.is_some());
        result
    }

    /// Wait for a connection that nobody reads with.
    fn borrow(&self, limit: Duration) -> Result<Borrowed<'_>, ReadError> {
        let started = Instant::now();
        let mut readers = locked(&self.readers);
        let connection = loop {
            self.check_open()?;
            if let Some(connection) = readers.idle.pop() {
                break connection;
            }
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(ReadError::TimedOut);
            }
            if readers.missing > 0 {
                readers.missing -= 1;
                drop(readers);
                match self.replacement(left) {
                    Ok(connection) => break connection,
                    Err(error) => {
                        locked(&self.readers).missing += 1;
                        return Err(error.into());
                    }
                }
            }
            // Not for longer, so that a closing store is noticed.
            readers = self
                .returned
                .wait_timeout(readers, left.min(Duration::from_millis(50)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        locked(&self.active).push(connection.clone());
        Ok(Borrowed {
            live: self,
            connection,
            broken: false,
        })
    }

    fn replacement(&self, limit: Duration) -> Result<Connection, EngineError> {
        let connection = {
            let _alone = turns::connecting(&self.layout, limit)?;
            self.opened.database.connect()?
        };
        let _reading = turns::reading(&self.layout, limit)?;
        configure(&connection, &self.config)?;
        Ok(connection)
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

    /// The connection for snapshots, which `close` can interrupt. The caller
    /// takes one snapshot at a time.
    pub(crate) fn with_connection<T>(
        &self,
        body: impl FnOnce(&Connection) -> T,
    ) -> Result<T, EngineError> {
        let _reading = turns::reading(&self.layout, self.config.busy_wait)?;
        let connection = &self.for_snapshots;
        locked(&self.active).push(connection.clone());
        let result = body(connection);
        locked(&self.active).retain(|other| !Arc::ptr_eq(other, connection));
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
