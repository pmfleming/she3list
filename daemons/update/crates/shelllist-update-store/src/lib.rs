//! Producer-owned observations. This database never authorizes deployment.
use anyhow::{Context, Result, ensure};
use futures::executor::block_on;
use shelllist_update_status::{HISTORY_LIMIT, HISTORY_MAX_BYTES, JobState, RunRecord};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub mod public;

pub const FILE_NAME: &str = "updates-turso-v1.db";
const APPLICATION: i64 = 0x53555044;
const SCHEMA: i64 = 1;

pub struct Store {
    connection: turso::Connection,
    _database: turso::Database,
    _file: File,
    _lock: Option<File>,
    path: PathBuf,
    mode: u32,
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
/// A regular `owner` file of at most `limit` bytes; longer input is rejected by its decoder.
fn read_limited(path: &Path, owner: u32, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    regular(path, false, false, owner, 0)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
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

/// Valid legacy run records, plus up to eight per-file errors.
fn legacy_runs(directory: &Path, owner: u32) -> Result<(Vec<RunRecord>, Vec<String>)> {
    let mut records = Vec::new();
    let mut errors = Vec::new();
    if !directory.try_exists()? {
        return Ok((records, errors));
    }
    let meta = fs::symlink_metadata(directory)?;
    ensure!(
        meta.is_dir() && meta.uid() == owner && meta.mode() & 0o022 == 0,
        "Untrusted legacy history"
    );
    for (index, entry) in fs::read_dir(directory)?.enumerate() {
        ensure!(index < HISTORY_LIMIT + 128, "Legacy history exceeds limit");
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let record = read_limited(&path, owner, HISTORY_MAX_BYTES)
            .and_then(|bytes| Ok(RunRecord::decode(&bytes)?))
            .and_then(|record| {
                ensure!(
                    path.file_stem().and_then(|s| s.to_str()) == Some(&record.job.id),
                    "Legacy identity mismatch"
                );
                Ok(record)
            });
        match record {
            Ok(record) => records.push(record),
            Err(error) if errors.len() < 8 => errors.push(format!("{}: {error:#}", path.display())),
            Err(_) => {}
        }
    }
    Ok((records, errors))
}
/// Present legacy lane projections, re-encoded after validation.
fn legacy_jobs(directory: &Path, owner: u32) -> Result<Vec<(&'static str, String)>> {
    let mut jobs = Vec::new();
    for lane in ["system", "ai-tools", "ai-tools-stale"] {
        let path = directory.join(format!("{lane}.json"));
        if fs::symlink_metadata(&path).is_ok() {
            let bytes = read_limited(&path, owner, shelllist_update_status::JOB_MAX_BYTES)?;
            let job = shelllist_update_status::JobStatus::decode(&bytes)?;
            jobs.push((lane, String::from_utf8(job.encode()?)?));
        }
    }
    Ok(jobs)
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
            regular(&side, write, false, owner, mode)?;
        }
    }
    Ok(())
}

impl Store {
    /// Legacy fallback is allowed only before this namespace is migrated.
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
        check_sidecars(path, write, owner, mode)?;
        let file = regular(path, write, write, owner, mode)?;
        let database = block_on(
            turso::Builder::new_local(path.to_str().context("Non-UTF8 database path")?)
                .with_io(turso::IoBackend::Syscall)
                .experimental_multiprocess_wal(true)
                .read_only(!write)
                .build(),
        )?;
        let held = file.metadata()?;
        let opened = fs::symlink_metadata(path)?;
        ensure!(
            opened.is_file() && held.ino() == opened.ino() && held.dev() == opened.dev(),
            "Database changed while opening"
        );
        let store = Self {
            connection: database.connect()?,
            _database: database,
            _file: file,
            _lock: lock,
            path: path.into(),
            mode,
        };
        store.connection.busy_timeout(Duration::from_millis(500))?;
        if write {
            store.initialize()?;
            store.permissions()?;
        }
        ensure!(
            store.integer("PRAGMA application_id")? == APPLICATION
                && store.integer("PRAGMA user_version")? == SCHEMA,
            "Unsupported update database identity/schema"
        );
        Ok(store)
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
            turso::params![run.job.id.clone(), run.lane.clone(), i64::try_from(run.job.started_at)?,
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
            self.put("jobs", &run.lane, &String::from_utf8(run.job.encode()?)?)?;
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

    pub fn prune(
        &self,
        now: u64,
        alive: impl Fn(&shelllist_update_status::JobStatus) -> bool,
    ) -> Result<()> {
        let mut records = self.runs()?;
        records.retain(|run| run.job.status != JobState::Running || !alive(&run.job));
        records.sort_by(|a, b| {
            (b.job.finished_at.unwrap_or(b.job.started_at), &b.job.id)
                .cmp(&(a.job.finished_at.unwrap_or(a.job.started_at), &a.job.id))
        });
        let plan = shelllist_update_status::retain(&records.iter().collect::<Vec<_>>(), now);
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

    /// One atomic, repeatable import. Legacy files remain untouched.
    pub fn import_history(&self, directory: &Path) -> Result<()> {
        if self.integer("SELECT count(*) FROM metadata WHERE key='history-imported'")? != 0 {
            return Ok(());
        }
        let owner = self._file.metadata()?.uid();
        let (records, errors) = legacy_runs(directory, owner)?;
        let jobs = directory
            .parent()
            .map(|state| legacy_jobs(&state.join("jobs"), owner))
            .transpose()?
            .unwrap_or_default();
        self.transaction(|| {
            for record in records {
                self.put_run(&record)?;
            }
            for (lane, payload) in jobs {
                self.put("jobs", lane, &payload)?;
            }
            for (index, error) in errors.iter().enumerate() {
                self.put("import-errors", &index.to_string(), error)?;
            }
            block_on(
                self.connection
                    .execute("INSERT INTO metadata VALUES ('history-imported','1'),('namespace:history','1') ON CONFLICT(key) DO NOTHING", ()),
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
