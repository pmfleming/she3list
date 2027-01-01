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
/// one that writes. They are made together when the file is opened, and never
/// later (`Opened::connections`).
pub(crate) const CONNECTIONS: usize = READERS + 2;

pub(crate) struct Live {
    // Dropped in this order: connections, then the database and its lock, which
    // `_opened` keeps.
    idle: Mutex<Vec<Connection>>,
    returned: Condvar,
    active: Mutex<Vec<Connection>>,
    for_snapshots: Connection,
    closing: AtomicBool,
    config: StoreConfig,
    layout: Layout,
    _opened: Opened,
    /// So that a test can ask the engine what it was given.
    #[cfg(test)]
    pub(crate) writer: std::sync::OnceLock<Connection>,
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
/// others at the end. If something is wrong with it, everything is closed soon.
struct Borrowed<'a> {
    live: &'a Live,
    connection: Connection,
}

impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        locked(&self.live.active).retain(|other| !Arc::ptr_eq(other, &self.connection));
        locked(&self.live.idle).push(self.connection.clone());
        self.live.returned.notify_one();
    }
}

fn configure(connection: &Connection, config: &StoreConfig) -> Result<(), EngineError> {
    let patience = config.busy_wait.min(config.read_limit);
    engine::configure_reader(connection, patience, config.read_cache_kib)
}

impl Live {
    pub(crate) fn new(
        mut opened: Opened,
        config: StoreConfig,
        layout: Layout,
        stopping: impl Fn() -> bool,
    ) -> Result<Self, EngineError> {
        let for_snapshots = opened.connections.pop().ok_or_else(|| {
            EngineError::Other("the database was opened without connections".into())
        })?;
        for_snapshots.set_busy_timeout(config.busy_wait);
        let idle = std::mem::take(&mut opened.connections);
        {
            let _reading = turns::reading(&layout, config.busy_wait, stopping)?;
            engine::set_cache(&for_snapshots, config.read_cache_kib)?;
            for connection in &idle {
                configure(connection, &config)?;
            }
        }
        Ok(Self {
            idle: Mutex::new(idle),
            returned: Condvar::new(),
            active: Mutex::default(),
            for_snapshots,
            closing: AtomicBool::new(false),
            config,
            layout,
            _opened: opened,
            #[cfg(test)]
            writer: std::sync::OnceLock::new(),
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
        let borrowed = self.borrow(self.config.read_limit)?;
        let connection = &borrowed.connection;
        let limit = self.config.read_limit;
        let reading = turns::reading(&self.layout, limit, || self.is_closing());
        self.check_open()?;
        // Until the last statement has ended.
        let _reading = reading?;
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
        if let Err(unread) = &mut result
            && unread.damage.is_none()
            && engine::in_transaction(connection)
        {
            unread.damage = Some("a read could not be ended".into());
        }
        result
    }

    /// Wait for a connection that nobody reads with.
    fn borrow(&self, limit: Duration) -> Result<Borrowed<'_>, ReadError> {
        let started = Instant::now();
        let mut idle = locked(&self.idle);
        let connection = loop {
            self.check_open()?;
            if let Some(connection) = idle.pop() {
                break connection;
            }
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(ReadError::TimedOut);
            }
            // Not for longer, so that a closing store is noticed.
            idle = self
                .returned
                .wait_timeout(idle, left.min(Duration::from_millis(50)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        locked(&self.active).push(connection.clone());
        Ok(Borrowed {
            live: self,
            connection,
        })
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

    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }

    /// Stop every read. Returns once nobody but the caller holds the database.
    pub(crate) fn stop(self: &Arc<Self>) {
        self.closing.store(true, Ordering::Release);
        let mut waited = Duration::ZERO;
        while Arc::strong_count(self) > 1 {
            for connection in locked(&self.active).iter() {
                // A `VACUUM INTO` that is interrupted while it begins reports a
                // busy file (0.8.4), and tries again for as long as it may.
                connection.set_busy_timeout(Duration::ZERO);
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

    /// Stop every read and let go of the database.
    pub(crate) fn close(self: Arc<Self>) {
        self.stop();
    }

    /// The connection for snapshots, which `close` can interrupt. The caller
    /// takes one snapshot at a time.
    pub(crate) fn with_connection<T>(
        &self,
        body: impl FnOnce(&Connection) -> T,
    ) -> Result<T, EngineError> {
        // Before it begins there is nothing that `close` could interrupt.
        let limit = self.config.busy_wait;
        let _reading = turns::reading(&self.layout, limit, || self.is_closing())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Files, Overflow, Registration, Store, TableLimit, files::Lock, testing::quick_config,
    };

    /// What is set is what the engine has, for every connection of a running
    /// store: the one that writes, those that read and the one for snapshots. The
    /// engine counts in KiB, which it gives back as a negative number, or in
    /// pages, of which 200 are the least.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_connection_has_the_cache_that_was_set() {
        for files in [Files::PerNamespace, Files::Shared] {
            for (kib, large, expected) in [(2048, true, (-65536, -2048)), (0, false, (-1024, 200))]
            {
                let root = tempfile::tempdir().expect("directory");
                let mut config = quick_config(root.path());
                (config.files, config.read_cache_kib) = (files, kib);
                let mut own = Registration::new("alpha", "alpha", Overflow::Refuse)
                    .migration("CREATE TABLE alpha__all(id INTEGER PRIMARY KEY) STRICT;")
                    .limit(TableLimit::RefuseBeyond {
                        table: "alpha__all",
                        max_rows: 1,
                    });
                if large {
                    own = own.large_writes();
                }
                let store = Store::start(config, vec![own]);
                let namespace = store.namespace("alpha");
                let ready = namespace.ready_within(Duration::from_secs(20)).await;
                ready.expect("ready");
                let live = store.parts[0].live().expect("open");
                let cache = |connection: &Connection| {
                    let size = engine::integer(connection, "PRAGMA cache_size", &[]);
                    size.expect("a number").expect("one")
                };
                let readers: Vec<_> = locked(&live.idle).iter().map(cache).collect();
                let writer = cache(live.writer.get().expect("the writer"));
                let found = (writer, readers, cache(&live.for_snapshots));
                assert_eq!(found, (expected.0, vec![expected.1; READERS], expected.1));
            }
        }
    }

    /// What `close` interrupts ends at once, also a snapshot, and does not go on
    /// for as long as the store waits for others.
    #[tokio::test(flavor = "multi_thread")]
    async fn closing_does_not_wait_out_the_patience_of_a_snapshot() {
        for files in [Files::PerNamespace, Files::Shared] {
            let root = tempfile::tempdir().expect("directory");
            let mut config = quick_config(root.path());
            (config.files, config.busy_wait) = (files, Duration::from_secs(30));
            let own = Registration::new("alpha", "alpha", Overflow::Refuse)
                .migration("CREATE TABLE alpha__all(id INTEGER PRIMARY KEY) STRICT;")
                .limit(TableLimit::RefuseBeyond {
                    table: "alpha__all",
                    max_rows: 1,
                });
            let store = Store::start(config, vec![own]);
            let namespace = store.namespace("alpha");
            let ready = namespace.ready_within(Duration::from_secs(20)).await;
            ready.expect("ready");
            let live = store.parts[0].live().expect("open");
            let copy = root.path().join("copy.db");
            let sql = format!("VACUUM INTO '{}'", copy.display());
            let copying = std::thread::spawn(move || {
                let _ = live.with_connection(|connection| {
                    std::thread::scope(|scope| {
                        // `close` has to meet a copy that has only just begun.
                        // There is no such moment to wait for, so every copy is
                        // interrupted there.
                        scope.spawn(|| {
                            while !live.is_closing() {
                                connection.interrupt();
                            }
                        });
                        while !live.is_closing() {
                            let _ = engine::run(connection, &sql, &[], None);
                            let _ = std::fs::remove_file(&copy);
                        }
                    });
                });
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
            let asked = Instant::now();
            assert!(store.shutdown(Duration::from_secs(60)).await);
            let took = asked.elapsed();
            copying.join().expect("no panic");
            assert!(took < Duration::from_secs(10), "{files:?}: {took:?}");
        }
    }

    /// Another process empties the log, and nobody may read meanwhile. Whoever
    /// waits for that, for a snapshot or to read, stops when the store closes.
    #[tokio::test(flavor = "multi_thread")]
    async fn closing_does_not_wait_for_those_who_wait_to_read() {
        for snapshot in [true, false] {
            let root = tempfile::tempdir().expect("directory");
            let mut config = quick_config(root.path());
            (config.busy_wait, config.read_limit) =
                (Duration::from_secs(30), Duration::from_secs(30));
            let own = Registration::new("alpha", "alpha", Overflow::Refuse)
                .migration("CREATE TABLE alpha__all(id INTEGER PRIMARY KEY) STRICT;")
                .limit(TableLimit::RefuseBeyond {
                    table: "alpha__all",
                    max_rows: 1,
                });
            let store = Store::start(config, vec![own]);
            let namespace = store.namespace("alpha");
            let ready = namespace.ready_within(Duration::from_secs(20)).await;
            ready.expect("ready");
            let live = store.parts[0].live().expect("open");
            let limit = Duration::from_secs(20);
            let other = Lock::exclusive_within(&live.layout.readers(), limit, || false)
                .expect("a lock")
                .expect("nobody reads for that long");
            let waiting = std::thread::spawn(move || {
                if snapshot {
                    live.with_connection(|_| ()).is_err()
                } else {
                    let all = Statement::new("SELECT id FROM alpha__all", Vec::new());
                    live.read("alpha", None, &[all]).is_err()
                }
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
            let asked = Instant::now();
            assert!(store.shutdown(Duration::from_secs(60)).await);
            let took = asked.elapsed();
            drop(other);
            assert!(waiting.join().expect("no panic"), "it did not wait");
            assert!(took < Duration::from_secs(10), "{snapshot}: {took:?}");
        }
    }
}
