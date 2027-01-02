//! Producer-owned observations. This database never authorizes deployment.
use anyhow::{Context, Result, ensure};
use futures::executor::block_on;
use shelllist_update_status::{HISTORY_LIMIT, JobState, JobStatus, RunRecord, Stored, retain};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

pub mod public;

pub const FILE_NAME: &str = "updates-turso-v1.db";
const APPLICATION: i64 = 0x53555044;
const SCHEMA: i64 = 1;

/// Within one process a database is opened once and shared. But the last one that closes it is
/// not shared any more a moment before its files are free, and who opens it in that moment is
/// refused. So one thread at a time opens or closes the same one. What tells them apart is what
/// Turso goes by too: the device and the number of the file.
static OPENS_OR_CLOSES: LazyLock<Mutex<HashMap<(u64, u64), Turn>>> = LazyLock::new(Mutex::default);
type Turn = Arc<Mutex<()>>;

/// Whose turn it is to open or close this database.
fn turn_of(file: &File) -> Result<Turn> {
    let file = file.metadata()?;
    let mut turns = one_at_a_time(&OPENS_OR_CLOSES);
    Ok(turns.entry((file.dev(), file.ino())).or_default().clone())
}

fn one_at_a_time<T>(turn: &Mutex<T>) -> MutexGuard<'_, T> {
    // No change to what it guards is made in halves, so nothing is broken where a thread has
    // panicked.
    turn.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A database that is open. Always there until it is dropped.
struct Open {
    database: Option<(turso::Connection, turso::Database)>,
    turn: Turn,
}

impl Open {
    fn new(path: &Path, file: &File, write: bool) -> Result<Self> {
        let turn = turn_of(file)?;
        let now = one_at_a_time(&turn);
        let database = block_on(
            turso::Builder::new_local(path.to_str().context("Non-UTF8 database path")?)
                .with_io(turso::IoBackend::Syscall)
                .experimental_multiprocess_wal(true)
                .read_only(!write)
                .build(),
        )?;
        let database = Some((database.connect()?, database));
        drop(now);
        Ok(Self { database, turn })
    }
}
impl std::ops::Deref for Open {
    type Target = turso::Connection;
    fn deref(&self) -> &turso::Connection {
        let open = self.database.as_ref();
        &open.expect("it is open until it is dropped").0
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _now = one_at_a_time(&self.turn);
        self.database = None;
    }
}

pub struct Store {
    connection: Open,
    _file: File,
    _lock: Option<File>,
    path: PathBuf,
    mode: u32,
}

const ATTEMPTS: u32 = 5;
const BETWEEN: Duration = Duration::from_millis(30);

/// It has no identity and no schema. Whoever writes it first may be about to give it both.
#[derive(Debug)]
struct NotBegun;

impl std::fmt::Display for NotBegun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unsupported update database identity/schema: nobody has begun it")
    }
}
impl std::error::Error for NotBegun {}

/// Another process is opening or closing it now. Nothing that says whose file it is or what is
/// in it is among these.
fn is_momentary(error: &anyhow::Error) -> bool {
    match error.downcast_ref::<turso::Error>() {
        Some(turso::Error::Busy(_)) => true,
        Some(turso::Error::IoError(kind, _)) => *kind == std::io::ErrorKind::NotFound,
        _ => error.is::<NotBegun>(),
    }
}

/// What `open` gives, tried again where the failure is one that passes.
fn opened<T>(mut open: impl FnMut() -> Result<T>) -> Result<T> {
    for attempt in 1..ATTEMPTS {
        match open() {
            Err(error) if is_momentary(&error) => {
                let error = format!("{error:#}");
                tracing::warn!(attempt, error, "the ledger is opened again in a moment");
            }
            done => return done,
        }
        std::thread::sleep(BETWEEN);
    }
    open()
}

fn regular(path: &Path, write: bool, create: bool, owner: u32, mode: u32) -> Result<File> {
    // Linux O_NOFOLLOW/O_NONBLOCK: reject links and avoid waiting on special files.
    let file = OpenOptions::new()
        .read(true)
        .write(write)
        .create(create)
        .mode(mode)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == owner && meta.mode() & 0o022 == 0,
        "Untrusted update storage file: {}",
        path.display()
    );
    Ok(file)
}

/// Only a missing final entry is absence; traversal and permission errors are not.
fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}
/// One writer; others wait briefly rather than queueing behind a stuck owner.
fn acquire(lock: &File) -> Result<()> {
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(error) => anyhow::bail!("Update database writer unavailable: {error}"),
        }
    }
}

/// The database directory's owner, after checking that no other user can
/// write it and that a writer owns it.
fn trusted_directory(path: &Path, write: bool) -> Result<u32> {
    let parent = path.parent().context("Missing update database parent")?;
    if write {
        fs::create_dir_all(parent)?;
    }
    let directory = fs::symlink_metadata(parent)?;
    ensure!(
        directory.is_dir() && directory.mode() & 0o022 == 0,
        "Untrusted update storage directory"
    );
    let owner = directory.uid();
    ensure!(
        !write || owner == rustix::process::geteuid().as_raw(),
        "Update writer must own its directory"
    );
    Ok(owner)
}

/// WAL sidecars belong to an existing database and have its owner and mode.
fn check_sidecars(path: &Path, write: bool, owner: u32, mode: u32) -> Result<()> {
    let exists = present(path)?;
    for suffix in ["-wal", "-shm", "-tshm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        if present(&side)? {
            ensure!(
                exists,
                "Orphaned update database sidecar; restore the matched database and WAL"
            );
            let trusted = regular(&side, write, false, owner, mode);
            // It can have gone by now, with the last one that had the database open.
            if present(&side)? {
                trusted?;
            }
        }
    }
    Ok(())
}

impl Store {
    /// `None`: the worker has not written this kind of observation yet.
    /// Missing storage is not an error; malformed, inaccessible or untrusted storage is.
    pub fn read_namespace(
        path: &Path,
        namespace: &str,
        public: bool,
    ) -> Result<Option<Vec<(String, String)>>> {
        if !present(path)? {
            return Ok(None);
        }
        let store = Self::open(path, false, public)?;
        if store.has_namespace(namespace)? {
            Ok(Some(store.observations(namespace)?))
        } else {
            Ok(None)
        }
    }

    /// Opens it. While another process opens it for the first time or closes it last, the files
    /// beside it come and go, and it can look as if nobody had begun it. So such a failure
    /// counts only when it is still there a moment later, and every other one at once.
    ///
    /// Within one process a database that is open is shared. So a writer that opens it while a
    /// reader of the same process has it open gets one that is read-only, and cannot write. In
    /// each of our programs one comes after the other.
    pub fn open(path: &Path, write: bool, public: bool) -> Result<Self> {
        let mode = if public { 0o644 } else { 0o600 };
        let owner = trusted_directory(path, write)?;
        let lock = if write {
            let lock = regular(&path.with_extension("db.lock"), true, true, owner, 0o600)?;
            acquire(&lock)?;
            Some(lock)
        } else {
            None
        };
        let store = opened(|| Self::connect(path, write, mode, owner))?;
        Ok(Self {
            _lock: lock,
            ..store
        })
    }

    fn connect(path: &Path, write: bool, mode: u32, owner: u32) -> Result<Self> {
        check_sidecars(path, write, owner, mode)?;
        let file = regular(path, write, write, owner, mode)?;
        let connection = Open::new(path, &file, write)?;
        let held = file.metadata()?;
        let opened = fs::symlink_metadata(path)?;
        ensure!(
            opened.is_file() && held.ino() == opened.ino() && held.dev() == opened.dev(),
            "Database changed while opening"
        );
        let store = Self {
            connection,
            _file: file,
            _lock: None,
            path: path.into(),
            mode,
        };
        store.connection.busy_timeout(Duration::from_millis(500))?;
        if write {
            store.initialize()?;
            store.permissions()?;
        }
        match (
            store.integer("PRAGMA application_id")?,
            store.integer("PRAGMA user_version")?,
        ) {
            (APPLICATION, SCHEMA) => Ok(store),
            (0, 0) => Err(NotBegun.into()),
            _ => anyhow::bail!("Unsupported update database identity/schema"),
        }
    }

    fn integer(&self, sql: &str) -> Result<i64> {
        block_on(async {
            let mut rows = self.connection.query(sql, ()).await?;
            Ok(rows
                .next()
                .await?
                .context("Missing database result")?
                .get::<i64>(0)?)
        })
    }

    fn initialize(&self) -> Result<()> {
        block_on(self.connection.execute("PRAGMA synchronous=FULL", ()))?;
        if self.integer("PRAGMA user_version")? != 0 {
            return Ok(());
        }
        ensure!(
            self.integer("PRAGMA application_id")? == 0
                && self
                    .integer("SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'")?
                    == 0,
            "Refusing to initialize an unrelated database"
        );
        self.transaction(|| {
            block_on(self.connection.execute_batch(format!("
                CREATE TABLE runs (id TEXT PRIMARY KEY, lane TEXT NOT NULL, started INTEGER NOT NULL,
                    retained INTEGER NOT NULL, running INTEGER NOT NULL, payload TEXT NOT NULL) STRICT;
                CREATE INDEX runs_order ON runs(started DESC, id DESC);
                CREATE INDEX runs_retention ON runs(retained);
                CREATE TABLE observations (namespace TEXT NOT NULL, key TEXT NOT NULL, payload TEXT NOT NULL,
                    PRIMARY KEY(namespace,key)) STRICT;
                CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
                PRAGMA application_id={APPLICATION}; PRAGMA user_version={SCHEMA};")))?;
            Ok(())
        })
    }

    fn permissions(&self) -> Result<()> {
        for suffix in ["", "-wal", "-shm", "-tshm"] {
            let path = PathBuf::from(format!("{}{suffix}", self.path.display()));
            if path.try_exists()? {
                let owner = self._file.metadata()?.uid();
                let file = regular(&path, true, false, owner, self.mode)?;
                file.set_permissions(fs::Permissions::from_mode(self.mode))?;
            }
        }
        Ok(())
    }

    fn transaction<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        block_on(self.connection.execute("BEGIN IMMEDIATE", ()))?;
        match action() {
            Ok(value) => {
                block_on(self.connection.execute("COMMIT", ()))?;
                Ok(value)
            }
            Err(error) => {
                let _ = block_on(self.connection.execute("ROLLBACK", ()));
                Err(error)
            }
        }
    }

    fn put_run(&self, run: &RunRecord) -> Result<()> {
        let payload = String::from_utf8(run.encode()?)?;
        block_on(self.connection.execute(
            "INSERT INTO runs VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET lane=excluded.lane,started=excluded.started,retained=excluded.retained,running=excluded.running,payload=excluded.payload",
            turso::params![run.job.id.clone(), run.lane.as_str(), i64::try_from(run.job.started_at)?,
                i64::try_from(run.job.finished_at.unwrap_or(run.job.started_at))?,
                i64::from(run.job.status == JobState::Running), payload]))?;
        Ok(())
    }

    pub fn publish(&self, run: &RunRecord) -> Result<()> {
        self.transaction(|| {
            self.put_run(run)?;
            block_on(self.connection.execute(
                "INSERT INTO metadata VALUES ('namespace:history','1') ON CONFLICT(key) DO NOTHING",
                (),
            ))?;
            self.put(
                "jobs",
                run.lane.as_str(),
                &String::from_utf8(run.job.encode()?)?,
            )?;
            block_on(self.connection.execute(
                "INSERT INTO metadata VALUES ('namespace:jobs','1') ON CONFLICT(key) DO NOTHING",
                (),
            ))?;
            Ok(())
        })?;
        self.permissions()
    }

    fn put(&self, namespace: &str, key: &str, payload: &str) -> Result<()> {
        ensure!(
            payload.len() <= 512 * 1024,
            "Observation exceeds storage bound"
        );
        block_on(self.connection.execute("INSERT INTO observations VALUES (?1,?2,?3) ON CONFLICT(namespace,key) DO UPDATE SET payload=excluded.payload",
            turso::params![namespace, key, payload]))?;
        Ok(())
    }

    pub fn replace(&self, namespace: &str, entries: &[(String, String)]) -> Result<()> {
        ensure!(entries.len() <= 1024, "Too many observations");
        self.transaction(|| {
            block_on(
                self.connection
                    .execute("DELETE FROM observations WHERE namespace=?1", [namespace]),
            )?;
            for (key, payload) in entries {
                self.put(namespace, key, payload)?;
            }
            block_on(self.connection.execute(
                "INSERT INTO metadata VALUES (?1,'1') ON CONFLICT(key) DO UPDATE SET value='1'",
                [format!("namespace:{namespace}")],
            ))?;
            Ok(())
        })?;
        self.permissions()
    }

    pub fn has_namespace(&self, namespace: &str) -> Result<bool> {
        block_on(async {
            let mut rows = self
                .connection
                .query(
                    "SELECT value FROM metadata WHERE key=?1",
                    [format!("namespace:{namespace}")],
                )
                .await?;
            Ok(rows.next().await?.is_some())
        })
    }

    pub fn observations(&self, namespace: &str) -> Result<Vec<(String, String)>> {
        block_on(async {
            let mut rows = self.connection.query("SELECT key,payload FROM observations WHERE namespace=?1 ORDER BY key LIMIT 1025", [namespace]).await?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await? {
                let payload: String = row.get(1)?;
                ensure!(
                    payload.len() <= 512 * 1024 && result.len() < 1024,
                    "Observation bounds exceeded"
                );
                result.push((row.get(0)?, payload));
            }
            Ok(result)
        })
    }

    pub fn runs(&self) -> Result<Vec<RunRecord>> {
        block_on(async {
            let mut rows = self
                .connection
                .query(
                    "SELECT payload FROM runs ORDER BY started DESC,id DESC LIMIT 1129",
                    (),
                )
                .await?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await? {
                ensure!(
                    result.len() < HISTORY_LIMIT + 128,
                    "History exceeds record limit"
                );
                let payload: String = row.get(0)?;
                result.push(RunRecord::decode(payload.as_bytes())?);
            }
            Ok(result)
        })
    }

    pub fn prune(&self, now: u64, alive: impl Fn(&JobStatus) -> bool) -> Result<()> {
        let mut records = self.runs()?;
        records.retain(|run| run.job.status != JobState::Running || !alive(&run.job));
        records.sort_by(|a, b| {
            (b.job.finished_at.unwrap_or(b.job.started_at), &b.job.id)
                .cmp(&(a.job.finished_at.unwrap_or(a.job.started_at), &a.job.id))
        });
        let plan = retain(&records.iter().collect::<Vec<_>>(), now);
        self.transaction(|| {
            for (run, keep) in records.iter().zip(&plan) {
                if !keep {
                    block_on(
                        self.connection
                            .execute("DELETE FROM runs WHERE id=?1", [run.job.id.as_str()]),
                    )?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
