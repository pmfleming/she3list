//! Private Turso store for saved cities, their last forecasts and the
//! accepted-location log. One worker thread owns the only connection.
use super::{
    catalog::{Catalog, City, HOME},
    config::ActivityConfig,
    model::WeatherState,
};
use crate::location_place::Place;
use anyhow::{Context, Result, anyhow, ensure};
use futures::executor::block_on;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use turso::{Connection, params};

const APPLICATION_ID: i64 = 0x4c4f4354;
const VERSION: i64 = 1;
const LEGACY: &str = "legacy-locations-v1";
/// Rows kept in the accepted-location log.
pub(crate) const LOG_ROWS: i64 = 200;
const SCHEMA: &str = "
CREATE TABLE store_meta(
 id INTEGER PRIMARY KEY CHECK(id=1),
 revision INTEGER NOT NULL CHECK(revision>0),
 next_id INTEGER NOT NULL CHECK(next_id>0)
) STRICT;
CREATE TABLE cities(
 id TEXT PRIMARY KEY CHECK(length(id) BETWEEN 1 AND 240 AND id<>'current-location'),
 name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 240),
 country TEXT NOT NULL CHECK(length(country)<=240),
 region TEXT NOT NULL CHECK(length(region)<=240),
 timezone TEXT NOT NULL CHECK(length(timezone) BETWEEN 1 AND 64),
 latitude REAL NOT NULL CHECK(latitude BETWEEN -90 AND 90),
 longitude REAL NOT NULL CHECK(longitude BETWEEN -180 AND 180),
 has_coordinates INTEGER NOT NULL CHECK(has_coordinates IN (0,1)),
 weather INTEGER NOT NULL CHECK(weather IN (0,1)),
 home INTEGER NOT NULL CHECK(home IN (0,1)),
 position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 31),
 CHECK(home=0 OR (has_coordinates=1 AND weather=1))
) STRICT;
CREATE UNIQUE INDEX cities_one_home ON cities(home) WHERE home=1;
CREATE UNIQUE INDEX cities_position ON cities(position);
CREATE TABLE forecasts(
 city_id TEXT PRIMARY KEY CHECK(length(city_id) BETWEEN 1 AND 240),
 fetched_unix_ms INTEGER NOT NULL CHECK(fetched_unix_ms>=0),
 payload BLOB NOT NULL CHECK(length(payload)<=1048576)
) STRICT;
CREATE TABLE location_log(
 id INTEGER PRIMARY KEY,
 accepted_unix_ms INTEGER NOT NULL CHECK(accepted_unix_ms>0),
 timezone TEXT NOT NULL CHECK(length(timezone) BETWEEN 1 AND 64),
 latitude REAL NOT NULL CHECK(latitude BETWEEN -90 AND 90),
 longitude REAL NOT NULL CHECK(longitude BETWEEN -180 AND 180),
 source TEXT NOT NULL CHECK(source IN ('ip','non_ip','manual','unknown')),
 accuracy_meters REAL CHECK(accuracy_meters IS NULL OR accuracy_meters>=0),
 mode TEXT CHECK(mode IS NULL OR mode IN ('automatic','manual'))
) STRICT;
CREATE INDEX location_log_accepted ON location_log(accepted_unix_ms);
CREATE TABLE migrations(
 name TEXT PRIMARY KEY,
 fingerprint TEXT NOT NULL,
 payload BLOB NOT NULL CHECK(length(payload)<=262144)
) STRICT;
";

fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn private_file(path: &Path, create: bool, exclusive: bool) -> Result<File> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "unsafe location store file {}",
            path.display()
        );
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .create_new(exclusive)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.uid() == rustix::process::geteuid().as_raw() && meta.nlink() == 1,
        "unsafe location store file ownership or hardlinks"
    );
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

// Held by the worker across reopens; released after the database has closed.
struct Ownership(File);
impl Drop for Ownership {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(%error, "location store ownership unlock failed");
        }
    }
}

/// Create the private store directory and take its ownership lock.
fn own(root: &Path) -> Result<Ownership> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let meta = fs::symlink_metadata(root)?;
    ensure!(
        meta.is_dir()
            && !meta.file_type().is_symlink()
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "unsafe location store directory"
    );
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let lock = private_file(&root.join("locations.db.lock"), true, false)?;
    lock.try_lock().context("location store already owned")?;
    Ok(Ownership(lock))
}

/// What a first open may create the store from. A reopen has none: it never
/// creates or seeds.
pub(crate) struct Seed {
    pub legacy: Option<PathBuf>,
    pub config: ActivityConfig,
}

/// Why a write did not land, or why the store cannot be used.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Failure {
    /// The disk (or the database) is full; freeing space is the remedy.
    pub disk_full: bool,
    /// The whole error, for the journal.
    pub cause: String,
}

impl Failure {
    pub(crate) fn new(error: &anyhow::Error) -> Self {
        // Turso types a full disk: the syscall backend reports ENOSPC as
        // `IoError(StorageFull, op)` and the engine its own limit as `DatabaseFull`.
        let disk_full = error.chain().any(|cause| {
            matches!(
                cause.downcast_ref::<turso::Error>(),
                Some(
                    turso::Error::DatabaseFull(_)
                        | turso::Error::IoError(std::io::ErrorKind::StorageFull, _)
                )
            ) || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::StorageFull)
        });
        Self {
            disk_full,
            cause: format!("{error:#}"),
        }
    }
}

/// What a write came to. What the store holds durably is the truth.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    Saved,
    /// Nothing changed; the catalog is the one the store now holds.
    NotSaved(Failure, Catalog),
    /// The store could not be reopened, so nothing is known until it is.
    Unavailable(Failure),
}

/// A failed write. `unknown` when the commit's outcome or the connection's
/// state cannot be known without reopening.
#[derive(Debug)]
struct Failed {
    error: anyhow::Error,
    unknown: bool,
}

impl From<anyhow::Error> for Failed {
    fn from(error: anyhow::Error) -> Self {
        Self {
            error,
            unknown: false,
        }
    }
}

impl Failed {
    fn unknown(error: anyhow::Error) -> Self {
        Self {
            error,
            unknown: true,
        }
    }
}

/// One accepted location, as the log keeps it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoggedLocation {
    pub accepted_unix_ms: i64,
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
    pub source: crate::model::LocationSource,
    pub accuracy_meters: Option<f64>,
    pub mode: Option<String>,
}

impl LoggedLocation {
    /// The log entry for an accepted location, or `None` if it is unusable.
    pub(crate) fn from_accepted(
        fix: &crate::model::AcceptedLocation,
        mode: Option<&str>,
    ) -> Option<Self> {
        let accepted_unix_ms = (fix.verified_at * 1000.0) as i64;
        (accepted_unix_ms > 0).then(|| Self {
            accepted_unix_ms,
            timezone: fix.timezone.clone(),
            latitude: fix.latitude,
            longitude: fix.longitude,
            source: fix.source,
            accuracy_meters: fix.accuracy_meters,
            mode: mode.map(str::to_owned),
        })
    }
    /// The logged location as an accepted one, for "last known".
    pub(crate) fn accepted(&self) -> crate::model::AcceptedLocation {
        crate::model::AcceptedLocation {
            timezone: self.timezone.clone(),
            latitude: self.latitude,
            longitude: self.longitude,
            verified_at: self.accepted_unix_ms as f64 / 1000.0,
            source: self.source,
            accuracy_meters: self.accuracy_meters,
        }
    }
}

// Fields drop in order: the connection, then Turso's handle, then the file.
pub(super) struct Database {
    conn: Connection,
    _database: turso::Database,
    _file: File,
    root: PathBuf,
}

impl Database {
    /// Open the store under `root`, whose ownership the caller holds. Only a
    /// first open (`seed`) may create, import or seed it.
    async fn open(root: &Path, seed: Option<&Seed>) -> Result<Self> {
        let path = root.join("locations.db");
        let (file, fresh) = match fs::symlink_metadata(&path) {
            Ok(_) => (private_file(&path, false, false)?, false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && seed.is_some() => {
                (private_file(&path, false, true)?, true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                anyhow::bail!("location store missing on reopen; not recreated")
            }
            Err(error) => return Err(error.into()),
        };
        ensure!(
            fresh || file.metadata()?.len() > 0 || root.join("locations.db-wal").try_exists()?,
            "preexisting empty location store; preserve for recovery"
        );
        for suffix in ["locations.db-wal", "locations.db-shm", "locations.db-tshm"] {
            if root.join(suffix).try_exists()? {
                drop(private_file(&root.join(suffix), false, false)?);
            }
        }
        let builder = turso::Builder::new_local(
            path.to_str()
                .ok_or_else(|| anyhow!("non-UTF8 location store path"))?,
        )
        .with_io(turso::IoBackend::Syscall)
        .experimental_multiprocess_wal(true);
        #[cfg(test)]
        let builder = match faults::io(root) {
            Some(io) => builder.with_io_impl(io),
            None => builder,
        };
        let database = builder.build().await?;
        let opened = fs::symlink_metadata(&path)?;
        let held = file.metadata()?;
        ensure!(
            opened.is_file() && opened.ino() == held.ino() && opened.dev() == held.dev(),
            "location store changed while opening"
        );
        let conn = database.connect()?;
        conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA cache_size=-2048;")
            .await?;
        let mut db = Self {
            conn,
            _database: database,
            _file: file,
            root: root.to_owned(),
        };
        if fresh {
            db.conn
                .transactional_batch(
                    format!(
                        "{SCHEMA} PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={VERSION};"
                    )
                    .split(';')
                    .filter(|s| !s.trim().is_empty()),
                    turso::transaction::TransactionBehavior::Immediate,
                )
                .await?;
        } else {
            ensure!(
                db.integer("PRAGMA application_id").await? == APPLICATION_ID
                    && db.integer("PRAGMA user_version").await? == VERSION,
                "unsupported location store identity or schema; preserve for recovery"
            );
        }
        if let Some(seed) = seed {
            db.adopt(seed.legacy.as_deref(), &seed.config).await?;
        }
        db.catalog().await?.validate()?;
        db.harden_sidecars()?;
        tracing::info!(path = %path.display(), engine = "turso", engine_version = "0.8.4",
            schema_version = VERSION, created = fresh, "location store opened");
        Ok(db)
    }

    async fn integer(&self, sql: &str) -> Result<i64> {
        Ok(self
            .conn
            .query(sql, ())
            .await?
            .next()
            .await?
            .context("missing scalar")?
            .get(0)?)
    }

    fn harden_sidecars(&self) -> Result<()> {
        for suffix in ["locations.db-wal", "locations.db-shm", "locations.db-tshm"] {
            let path = self.root.join(suffix);
            match fs::symlink_metadata(&path) {
                Ok(_) => drop(private_file(&path, false, false)?),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Run `work` in one immediate transaction. A failed COMMIT or ROLLBACK,
    /// or sidecars left unprotected, make the outcome unknown: only a reopen
    /// can say what is durable. A failed write is never replayed.
    async fn transaction<T>(
        &mut self,
        work: impl AsyncFnOnce(&Connection) -> Result<T>,
    ) -> Result<T, Failed> {
        self.conn
            .execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(anyhow::Error::from)?;
        let result = match work(&self.conn).await {
            Ok(value) => match self.commit().await {
                Ok(()) => Ok(value),
                Err(error) => Err(Failed::unknown(error)),
            },
            // Turso has already rolled the transaction back, or ROLLBACK does.
            Err(error) if self.conn.is_autocommit().unwrap_or(false) => Err(error.into()),
            Err(error) => match self.rollback().await {
                Ok(()) => Err(error.into()),
                Err(rollback) => Err(Failed::unknown(
                    error.context(format!("location store rollback failed: {rollback}")),
                )),
            },
        };
        let hardened = self.harden_sidecars();
        #[cfg(test)]
        let hardened = faults::injected(&self.root, Fault::Sidecar).map_or(hardened, Err);
        if let Err(error) = hardened {
            return Err(Failed::unknown(
                error.context("location store sidecar protection failed"),
            ));
        }
        result
    }

    async fn commit(&self) -> Result<()> {
        #[cfg(test)]
        if let Some(error) = faults::injected(&self.root, Fault::LostCommit) {
            return Err(error);
        }
        self.conn.execute("COMMIT", ()).await?;
        #[cfg(test)]
        if let Some(error) = faults::injected(&self.root, Fault::LandedCommit) {
            return Err(error);
        }
        Ok(())
    }

    async fn rollback(&self) -> Result<()> {
        #[cfg(test)]
        if let Some(error) = faults::injected(&self.root, Fault::Rollback) {
            return Err(error);
        }
        self.conn.execute("ROLLBACK", ()).await?;
        Ok(())
    }

    /// Import the legacy JSON catalog once, or seed a new one. The legacy file
    /// is kept, with a private copy named by its hash beside the database.
    async fn adopt(&mut self, legacy: Option<&Path>, seed: &ActivityConfig) -> Result<()> {
        let bytes = match legacy.map(fs::read) {
            Some(Ok(bytes)) => Some(bytes),
            Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => None,
            Some(Err(error)) => return Err(error).context("read legacy city store"),
            None => None,
        };
        let hash = bytes
            .as_deref()
            .map(fingerprint)
            .unwrap_or_else(|| "missing".into());
        let previous = self
            .conn
            .query("SELECT fingerprint FROM migrations WHERE name=?", [LEGACY])
            .await?
            .next()
            .await?;
        if let Some(row) = previous {
            let previous: String = row.get(0)?;
            // Moving the original away is fine; changed content is not a second import.
            ensure!(
                bytes.is_none() || previous == hash,
                "legacy city store changed after import; explicit reconciliation required"
            );
            return Ok(());
        }
        let catalog = match &bytes {
            Some(bytes) => {
                ensure!(bytes.len() <= 256 * 1024, "legacy city store too large");
                let catalog: Catalog = serde_json::from_slice(bytes)
                    .context("invalid legacy city store; original preserved")?;
                catalog.validate()?;
                catalog
            }
            None => Catalog::seed(seed),
        };
        if let Some(bytes) = &bytes {
            let backup = self.root.join(format!("legacy-locations-{hash}.json"));
            if backup.try_exists()? {
                ensure!(fs::read(&backup)? == *bytes, "legacy city backup mismatch");
                drop(private_file(&backup, false, false)?);
            } else {
                let mut file = private_file(&backup, false, true)?;
                file.write_all(bytes)?;
                file.sync_all()?;
                File::open(&self.root)?.sync_all()?;
            }
        }
        let payload = bytes.unwrap_or_default();
        self.transaction(async |conn| {
            write_catalog(conn, &catalog).await?;
            conn.execute(
                "INSERT INTO migrations VALUES(?,?,?)",
                params![LEGACY, hash, payload],
            )
            .await?;
            Ok(())
        })
        .await
        .map_err(|failed| failed.error)
    }

    async fn catalog(&self) -> Result<Catalog> {
        let mut meta = self
            .conn
            .query("SELECT revision,next_id FROM store_meta WHERE id=1", ())
            .await?;
        let row = meta
            .next()
            .await?
            .context("location store metadata missing")?;
        let (revision, next_id): (i64, i64) = (row.get(0)?, row.get(1)?);
        let mut rows = self
            .conn
            .query(
                "SELECT id,name,country,region,timezone,latitude,longitude,has_coordinates,weather,home FROM cities ORDER BY position",
                (),
            )
            .await?;
        let mut cities = Vec::new();
        while let Some(row) = rows.next().await? {
            let id: String = row.get(0)?;
            let home = row.get::<i64>(9)? == 1;
            ensure!(home == (id == HOME), "Home row and Home identity disagree");
            cities.push(City {
                id,
                place: Place {
                    name: row.get(1)?,
                    country: row.get(2)?,
                    region: row.get(3)?,
                    timezone: row.get(4)?,
                    latitude: row.get(5)?,
                    longitude: row.get(6)?,
                },
                has_coordinates: row.get::<i64>(7)? == 1,
                weather: row.get::<i64>(8)? == 1,
            });
        }
        let catalog = Catalog {
            version: 1,
            revision: u64::try_from(revision)?,
            next_id: u64::try_from(next_id)?,
            cities,
        };
        catalog.validate()?;
        Ok(catalog)
    }

    async fn save_catalog(&mut self, catalog: Catalog) -> Result<(), Failed> {
        catalog.validate()?;
        self.transaction(async |conn| write_catalog(conn, &catalog).await)
            .await
    }

    /// Replace each city's stored forecast with a fresh reading, together.
    async fn save_forecasts(&mut self, forecasts: Vec<WeatherState>) -> Result<(), Failed> {
        let mut rows = Vec::new();
        for mut forecast in forecasts {
            // Presentation is recomputed on load; only the reading is kept.
            forecast.display = None;
            for hour in &mut forecast.hourly {
                hour.display = None;
            }
            for day in &mut forecast.daily {
                day.display = None;
            }
            rows.push((
                forecast.id.clone(),
                forecast.updated_unix_ms.max(0),
                serde_json::to_vec(&forecast).map_err(anyhow::Error::from)?,
            ));
        }
        self.transaction(async |conn| {
            for (id, fetched, payload) in rows {
                conn.execute(
                    "INSERT INTO forecasts VALUES(?,?,?) ON CONFLICT(city_id) DO UPDATE SET fetched_unix_ms=excluded.fetched_unix_ms, payload=excluded.payload",
                    params![id, fetched, payload],
                )
                .await?;
            }
            Ok(())
        })
        .await
    }

    async fn forecasts(&self) -> Result<Vec<WeatherState>> {
        let mut rows = self
            .conn
            .query("SELECT city_id,payload FROM forecasts ORDER BY city_id", ())
            .await?;
        let mut forecasts = Vec::new();
        while let Some(row) = rows.next().await? {
            let id: String = row.get(0)?;
            let payload: Vec<u8> = row.get(1)?;
            // One unreadable row must not hide the others.
            match serde_json::from_slice::<WeatherState>(&payload) {
                Ok(forecast) if forecast.id == id => forecasts.push(forecast),
                Ok(_) | Err(_) => tracing::warn!(city = %id, "stored forecast unreadable; skipped"),
            }
        }
        Ok(forecasts)
    }

    async fn record_location(&mut self, entry: LoggedLocation) -> Result<(), Failed> {
        let source = serde_json::to_value(entry.source)
            .map_err(anyhow::Error::from)?
            .as_str()
            .unwrap_or("unknown")
            .to_owned();
        self.transaction(async |conn| {
            conn.execute(
                "INSERT INTO location_log(accepted_unix_ms,timezone,latitude,longitude,source,accuracy_meters,mode) VALUES(?,?,?,?,?,?,?)",
                params![
                    entry.accepted_unix_ms,
                    entry.timezone.clone(),
                    entry.latitude,
                    entry.longitude,
                    source,
                    entry.accuracy_meters,
                    entry.mode.clone()
                ],
            )
            .await?;
            conn.execute(
                "DELETE FROM location_log WHERE id <= (SELECT max(id) FROM location_log) - ?",
                params![LOG_ROWS],
            )
            .await?;
            Ok(())
        })
        .await
    }

    async fn last_location(&self) -> Result<Option<LoggedLocation>> {
        let mut rows = self
            .conn
            .query(
                "SELECT accepted_unix_ms,timezone,latitude,longitude,source,accuracy_meters,mode FROM location_log ORDER BY id DESC LIMIT 1",
                (),
            )
            .await?;
        let Some(row) = rows.next().await? else {
            return Ok(None);
        };
        let source: String = row.get(4)?;
        Ok(Some(LoggedLocation {
            accepted_unix_ms: row.get(0)?,
            timezone: row.get(1)?,
            latitude: row.get(2)?,
            longitude: row.get(3)?,
            source: serde_json::from_value(serde_json::Value::String(source))?,
            accuracy_meters: row.get(5)?,
            mode: row.get(6)?,
        }))
    }

    async fn checkpoint(&self) -> Result<()> {
        let mut rows = self
            .conn
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await?;
        let row = rows.next().await?.context("missing checkpoint result")?;
        ensure!(row.get::<i64>(0)? == 0, "location store checkpoint busy");
        self.harden_sidecars()
    }
}

/// Replace the catalog rows and metadata; the caller owns the transaction.
async fn write_catalog(conn: &Connection, catalog: &Catalog) -> Result<()> {
    conn.execute("DELETE FROM cities", ()).await?;
    conn.execute("DELETE FROM store_meta", ()).await?;
    conn.execute(
        "INSERT INTO store_meta VALUES(1,?,?)",
        params![
            i64::try_from(catalog.revision)?,
            i64::try_from(catalog.next_id)?
        ],
    )
    .await?;
    for (position, city) in catalog.cities.iter().enumerate() {
        let place = &city.place;
        conn.execute(
            "INSERT INTO cities VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![
                city.id.clone(),
                place.name.clone(),
                place.country.clone(),
                place.region.clone(),
                place.timezone.clone(),
                place.latitude,
                place.longitude,
                i64::from(city.has_coordinates),
                i64::from(city.weather),
                i64::from(city.id == HOME),
                i64::try_from(position)?
            ],
        )
        .await?;
    }
    // Forecasts of removed cities go with them; the current location's stays.
    conn.execute(
        "DELETE FROM forecasts WHERE city_id<>'current-location' AND city_id NOT IN (SELECT id FROM cities)",
        (),
    )
    .await?;
    let homes = conn
        .query("SELECT count(*) FROM cities WHERE home=1", ())
        .await?
        .next()
        .await?
        .context("missing Home count")?
        .get::<i64>(0)?;
    ensure!(homes == 1, "exactly one Home is required");
    Ok(())
}

/// How long an unavailable store waits between reopen attempts.
const REOPEN_INTERVAL: Duration = Duration::from_secs(10);

/// Why the store is unavailable; `None` while it is open.
type Availability = Arc<Mutex<Option<Failure>>>;

fn availability(shared: &Availability) -> std::sync::MutexGuard<'_, Option<Failure>> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The worker's hold on the store. Fields drop in order: the database (its
/// connection and Turso's handle) closes before the lock is released.
struct Worker {
    /// `None` while the store is unavailable.
    db: Option<Database>,
    /// Taken by the first open and held from then on, across every reopen.
    ownership: Option<Ownership>,
    root: PathBuf,
    /// Until the first open succeeds, a retry may still create and seed the
    /// store from what was decided at startup.
    seed: Option<Seed>,
    /// When an unavailable store may next be reopened.
    retry_at: Instant,
    /// Shared with every handle.
    failure: Availability,
}

impl Worker {
    /// The open database. While the store is unavailable, first reopen it, at
    /// most once per `REOPEN_INTERVAL`; otherwise fail at once.
    async fn database(&mut self) -> Result<&mut Database, Failure> {
        if self.db.is_none() {
            if Instant::now() < self.retry_at {
                return Err(availability(&self.failure)
                    .clone()
                    .unwrap_or_else(|| Failure {
                        disk_full: false,
                        cause: "location store closed".into(),
                    }));
            }
            self.reopen().await?;
        }
        Ok(self.db.as_mut().expect("reopened"))
    }

    /// Open the store through the normal open path. Once it has opened, a
    /// reopen never creates or seeds it, and the ownership lock stays held.
    async fn reopen(&mut self) -> Result<(), Failure> {
        // Both Turso handles go first: while either lives, Turso's registry
        // hands back the same in-memory instance instead of reading the disk.
        self.db = None;
        let opened = async {
            #[cfg(test)]
            if let Some(error) = faults::injected(&self.root, Fault::Reopen) {
                return Err(error);
            }
            if self.ownership.is_none() {
                self.ownership = Some(own(&self.root)?);
            }
            Database::open(&self.root, self.seed.as_ref()).await
        };
        match opened.await {
            Ok(db) => {
                self.seed = None;
                if availability(&self.failure).take().is_some() {
                    tracing::info!("location store reopened");
                }
                self.db = Some(db);
                Ok(())
            }
            Err(error) => Err(self.unavailable(&error)),
        }
    }

    /// Mark the store unavailable until a reopen succeeds.
    fn unavailable(&mut self, error: &anyhow::Error) -> Failure {
        self.db = None;
        self.retry_at = Instant::now() + REOPEN_INTERVAL;
        let failure = Failure::new(error);
        let mut shared = availability(&self.failure);
        if shared.as_ref() != Some(&failure) {
            tracing::warn!(cause = %failure.cause, "location store unavailable");
        }
        *shared = Some(failure.clone());
        failure
    }

    /// The catalog the store holds.
    async fn durable(&mut self) -> Result<Catalog, Failure> {
        let read = self.database().await?.catalog().await;
        read.map_err(|error| self.unavailable(&error))
    }

    /// Run one write. When its outcome is unknown, reopen and read what is
    /// durable: `attempted` counts as saved only if that is what the store holds.
    async fn write(
        &mut self,
        attempted: Option<&Catalog>,
        work: impl AsyncFnOnce(&mut Database) -> Result<(), Failed>,
    ) -> Outcome {
        let db = match self.database().await {
            Ok(db) => db,
            Err(failure) => return Outcome::Unavailable(failure),
        };
        let Err(failed) = work(db).await else {
            return Outcome::Saved;
        };
        let cause = Failure::new(&failed.error);
        tracing::warn!(cause = %cause.cause, unknown = failed.unknown, "location store write failed");
        if failed.unknown
            && let Err(failure) = self.reopen().await
        {
            return Outcome::Unavailable(failure);
        }
        match self.durable().await {
            Ok(durable) if attempted == Some(&durable) => Outcome::Saved,
            Ok(durable) => Outcome::NotSaved(cause, durable),
            Err(failure) => Outcome::Unavailable(failure),
        }
    }

    async fn read<T>(&mut self, read: impl AsyncFnOnce(&Database) -> Result<T>) -> Result<T> {
        let db = self
            .database()
            .await
            .map_err(|failure| anyhow!(failure.cause))?;
        read(db).await
    }
}

type Job = Box<dyn FnOnce(&mut Worker) + Send>;
enum Command {
    Job(Job),
    Shutdown(oneshot::Sender<Result<()>>),
}

/// The session's handle on the location store; cheap to clone.
#[derive(Clone)]
pub(crate) struct LocationStore {
    sender: Arc<mpsc::Sender<Command>>,
    failure: Availability,
}

impl LocationStore {
    /// Start the store's worker and open (creating if needed) the store under
    /// `root`, importing `legacy` once or seeding from `config`. If that open
    /// fails, the store is unavailable and later calls retry it, with the
    /// same seed, like any reopen.
    pub(crate) async fn start(
        root: PathBuf,
        legacy: Option<PathBuf>,
        config: ActivityConfig,
    ) -> Result<(Self, Result<Catalog, Failure>)> {
        let (sender, mut receiver) = mpsc::channel::<Command>(16);
        let (ready_tx, ready_rx) = oneshot::channel();
        let failure = Availability::default();
        let mut worker = Worker {
            db: None,
            ownership: None,
            root,
            seed: Some(Seed { legacy, config }),
            retry_at: Instant::now(),
            failure: Arc::clone(&failure),
        };
        std::thread::Builder::new()
            .name("location-database".into())
            .spawn(move || {
                let _ = ready_tx.send(block_on(worker.durable()));
                let mut shutdowns = Vec::new();
                while let Some(command) = receiver.blocking_recv() {
                    match command {
                        Command::Job(job) => job(&mut worker),
                        Command::Shutdown(reply) => {
                            receiver.close();
                            shutdowns.push(reply);
                        }
                    }
                }
                let result = match &worker.db {
                    Some(db) => block_on(db.checkpoint()),
                    None => Ok(()),
                };
                let message = result.as_ref().err().map(ToString::to_string);
                drop(worker);
                for reply in shutdowns {
                    let _ = reply.send(match &message {
                        Some(error) => Err(anyhow!(error.clone())),
                        None => Ok(()),
                    });
                }
            })?;
        let opened = ready_rx
            .await
            .map_err(|_| anyhow!("location store worker startup failed"))?;
        let store = Self {
            sender: Arc::new(sender),
            failure,
        };
        Ok((store, opened))
    }

    /// Start the store, or fail (releasing it) if it does not open.
    #[cfg(test)]
    pub(crate) async fn open(
        root: PathBuf,
        legacy: Option<PathBuf>,
        config: ActivityConfig,
    ) -> Result<(Self, Catalog)> {
        let (store, opened) = Self::start(root, legacy, config).await?;
        match opened {
            Ok(catalog) => Ok((store, catalog)),
            Err(failure) => {
                store.shutdown().await?;
                Err(anyhow!(failure.cause))
            }
        }
    }

    async fn call<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Worker) -> T + Send + 'static,
    ) -> Result<T> {
        let (tx, rx) = oneshot::channel();
        self.sender
            .send(Command::Job(Box::new(move |worker| {
                let _ = tx.send(operation(worker));
            })))
            .await
            .map_err(|_| anyhow!("location store worker closed"))?;
        rx.await
            .map_err(|_| anyhow!("location store worker failed; outcome unknown"))
    }

    /// Why the store cannot be used right now, if it cannot.
    pub(crate) fn unavailable(&self) -> Option<Failure> {
        availability(&self.failure).clone()
    }

    /// Reopen an unavailable store, at most once per `REOPEN_INTERVAL`, and
    /// return the catalog it holds. Nothing else is done.
    pub(crate) async fn recover(&self) -> Result<Catalog, Failure> {
        self.call(|worker| block_on(worker.durable()))
            .await
            .unwrap_or_else(|error| Err(Failure::new(&error)))
    }

    async fn write(
        &self,
        operation: impl FnOnce(&mut Worker) -> Outcome + Send + 'static,
    ) -> Outcome {
        self.call(operation)
            .await
            .unwrap_or_else(|error| Outcome::Unavailable(Failure::new(&error)))
    }

    pub(crate) async fn save_catalog(&self, catalog: Catalog) -> Outcome {
        self.write(move |worker| {
            block_on(worker.write(Some(&catalog), async |db| {
                db.save_catalog(catalog.clone()).await
            }))
        })
        .await
    }

    pub(crate) async fn save_forecasts(&self, forecasts: Vec<WeatherState>) -> Outcome {
        self.write(move |worker| {
            block_on(worker.write(None, async |db| db.save_forecasts(forecasts).await))
        })
        .await
    }

    pub(crate) async fn record_location(&self, entry: LoggedLocation) -> Outcome {
        self.write(move |worker| {
            block_on(worker.write(None, async |db| db.record_location(entry).await))
        })
        .await
    }

    pub(crate) async fn last_location(&self) -> Result<Option<LoggedLocation>> {
        self.call(|worker| block_on(worker.read(async |db| db.last_location().await)))
            .await?
    }

    pub(crate) async fn forecasts(&self) -> Result<Vec<WeatherState>> {
        self.call(|worker| block_on(worker.read(async |db| db.forecasts().await)))
            .await?
    }

    #[cfg(test)]
    pub(crate) async fn catalog(&self) -> Result<Catalog> {
        self.call(|worker| block_on(worker.read(async |db| db.catalog().await)))
            .await?
    }

    pub(crate) async fn shutdown(&self) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.sender
            .send(Command::Shutdown(tx))
            .await
            .map_err(|_| anyhow!("location store worker closed"))?;
        rx.await
            .map_err(|_| anyhow!("location store worker shutdown failed"))?
    }
}

#[cfg(test)]
pub(crate) mod faults;
#[cfg(test)]
use faults::Fault;
#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "the file with the places from before the store is JSON"
)]
mod tests;
