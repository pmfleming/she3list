//! What a process tells the store at start.
use crate::{faults::Faults, guard};
use std::{path::PathBuf, time::Duration};
use store_logic::{
    directory::Files,
    queue::{Limits, Overflow},
    recovery::Copies,
};

/// Settings of the whole store. Every process should use the same directory
/// and the same limits.
#[derive(Clone, Debug)]
pub struct StoreConfig {
    /// A private directory for the database and everything beside it.
    pub directory: PathBuf,
    /// A file for each namespace, which is the default, or one for all of them.
    /// The first process to use a directory settles it; one that is set
    /// differently is kept out.
    pub files: Files,
    /// How long a transaction waits for another process to let go of the file.
    /// Must be longer than every namespace's transaction limit, or a slow but
    /// lawful transaction elsewhere makes this process report failures.
    pub busy_wait: Duration,
    /// How long opening waits for another process that is opening, checking or
    /// recovering the database.
    pub open_wait: Duration,
    /// Pause between attempts to open a database that cannot be opened.
    pub retry: Duration,
    /// How often to look whether recovery was asked for, whether the file is still
    /// the one that was opened, whether a namespace lock became free, and whether a
    /// snapshot or a sweep is due. Whoever writes does not rely on it: the file is
    /// compared at every commit as well.
    pub poll: Duration,
    /// Limit of one read.
    pub read_limit: Duration,
    /// Limit of one namespace's migrations.
    pub migration_limit: Duration,
    /// `None`: only on request. A namespace can take none at all, see
    /// [`Registration::copies`].
    pub snapshot_interval: Option<Duration>,
    pub snapshots_kept: usize,
    /// How often old rows are deleted when nothing is written.
    pub sweep_interval: Duration,
    /// How much of the database each connection that reads keeps in memory.
    /// There are five for each file: four for reads and one for snapshots. The one
    /// that writes has a setting of its own, [`Registration::write_cache_kib`]. The
    /// engine takes no less than 200 pages, 800 KiB.
    pub read_cache_kib: u32,
    /// Only for tests, where several stores play several processes.
    pub(crate) several_in_one_process: bool,
    pub(crate) faults: Faults,
}

impl StoreConfig {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            files: Files::PerNamespace,
            busy_wait: Duration::from_secs(5),
            open_wait: Duration::from_secs(30),
            retry: Duration::from_secs(2),
            poll: Duration::from_secs(5),
            read_limit: Duration::from_secs(5),
            migration_limit: Duration::from_secs(30),
            snapshot_interval: Some(Duration::from_secs(6 * 60 * 60)),
            snapshots_kept: 5,
            sweep_interval: Duration::from_secs(60 * 60),
            read_cache_kib: 1024,
            several_in_one_process: false,
            faults: Faults::default(),
        }
    }

    /// Break this store on demand. See [`crate::testing`].
    #[cfg(any(test, feature = "testing"))]
    pub fn with_faults(mut self, faults: &Faults) -> Self {
        self.faults = faults.clone();
        self
    }
}

/// One schema change. Versions count 1, 2, 3, ... without gaps, and a released
/// migration is never edited.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub version: u32,
    pub sql: &'static str,
}

/// How large one table may become. Every table needs exactly one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableLimit {
    /// Delete the rows with the smallest `order_by` beyond `max_rows`, and
    /// those older than `max_age`, for which `order_by` must hold Unix
    /// milliseconds.
    KeepNewest {
        table: &'static str,
        order_by: &'static str,
        max_rows: u64,
        max_age: Option<Duration>,
    },
    /// Never delete anything: refuse the write that would exceed the limit.
    RefuseBeyond { table: &'static str, max_rows: u64 },
}

impl TableLimit {
    pub(crate) fn table(&self) -> &'static str {
        match self {
            Self::KeepNewest { table, .. } | Self::RefuseBeyond { table, .. } => table,
        }
    }
    /// How many rows are left when the old ones have been deleted, if any are.
    pub(crate) fn kept(&self) -> Option<u64> {
        match self {
            Self::KeepNewest { max_rows, .. } => Some(*max_rows),
            Self::RefuseBeyond { .. } => None,
        }
    }
}

/// A namespace this process writes.
#[derive(Clone, Debug)]
pub struct Registration {
    /// Lower-case letters and digits. All its tables are named `<name>__...`.
    pub name: &'static str,
    /// Never changes. Tells this namespace from another service's of the same
    /// name.
    pub identity: &'static str,
    pub migrations: Vec<Migration>,
    pub limits: Vec<TableLimit>,
    pub overflow: Overflow,
    pub queue: Limits,
    /// Limit of one transaction once it has begun, 1 s by default. The file's
    /// write lock is held for no longer than this. If all namespaces share one
    /// file, everybody else may have to wait that long, and it must be shorter
    /// than [`StoreConfig::busy_wait`] of every process.
    pub transaction_limit: Duration,
    /// How much of the database the connection that writes keeps in memory, 1
    /// MiB by default. A transaction that changes more than fits becomes slow,
    /// see [`Registration::large_writes`]. The memory is taken as it is needed.
    /// Namespaces of one process that share a file share the connection too, and
    /// the largest of their settings holds.
    pub write_cache_kib: u32,
    /// Limit of the values one transaction stores, in bytes.
    pub max_transaction_bytes: u64,
    /// What the store keeps beside the database, and what it does if that is
    /// damaged or missing. By default there are snapshots, and a person chooses.
    /// With [`Copies::AskEachTime`] there are none, and a person chooses as well.
    /// With [`Copies::OnlyDamaged`] and [`Copies::Never`] there are none, and it
    /// starts empty at once. Anything but the default needs a file for each
    /// namespace, because a snapshot of a shared one holds the data of all of
    /// them.
    ///
    /// Copies of earlier times that this setting does not allow are deleted when
    /// the database is opened.
    pub copies: Copies,
    /// A directory for contents that are too large for rows, at
    /// [`crate::Ready::contents`]. No by default. It belongs to the database:
    /// only the owner gets it, and it goes where the database goes when that is
    /// replaced by an empty one. It needs a file for each namespace.
    pub contents: bool,
}

impl Registration {
    pub fn new(name: &'static str, identity: &'static str, overflow: Overflow) -> Self {
        Self {
            name,
            identity,
            migrations: Vec::new(),
            limits: Vec::new(),
            overflow,
            queue: Limits {
                jobs: 1024,
                bytes: 32 << 20,
            },
            transaction_limit: Duration::from_secs(1),
            write_cache_kib: 1024,
            max_transaction_bytes: 32 << 20,
            copies: Copies::Snapshots,
            contents: false,
        }
    }

    /// Set what the store keeps beside the database.
    pub fn copies(mut self, copies: Copies) -> Self {
        self.copies = copies;
        self
    }

    /// Have a directory for large contents.
    pub fn with_contents(mut self) -> Self {
        self.contents = true;
        self
    }

    /// For a namespace that writes megabytes at once: a cache of 64 MiB for the
    /// connection that writes, and 4 s for a transaction. The largest that is
    /// allowed, 32 MiB, then takes less than one second on an idle computer.
    pub fn large_writes(mut self) -> Self {
        self.write_cache_kib = 64 << 10;
        self.transaction_limit = Duration::from_secs(4);
        self
    }

    /// Add the next migration.
    pub fn migration(mut self, sql: &'static str) -> Self {
        let version = u32::try_from(self.migrations.len()).map_or(u32::MAX, |count| count + 1);
        self.migrations.push(Migration { version, sql });
        self
    }

    pub fn limit(mut self, limit: TableLimit) -> Self {
        self.limits.push(limit);
        self
    }

    pub(crate) fn fault(&self, files: Files) -> Option<String> {
        if !guard::valid_namespace(self.name) {
            return Some(format!("`{}` cannot be a namespace", self.name));
        }
        if files == Files::Shared && self.copies != Copies::Snapshots {
            return Some(
                "a namespace without snapshots needs a file of its own: a snapshot of a shared \
                 one holds the data of all namespaces"
                    .into(),
            );
        }
        if files == Files::Shared && self.contents {
            return Some(
                "a directory for large contents needs a file for each namespace: a shared one is \
                 replaced for all namespaces together"
                    .into(),
            );
        }
        if self.identity.is_empty() {
            return Some("the identity is empty".into());
        }
        if self.transaction_limit.is_zero() || self.queue.jobs == 0 || self.write_cache_kib == 0 {
            return Some("a queue, time or cache limit is zero".into());
        }
        let prefix = format!("{}__", self.name);
        for (index, limit) in self.limits.iter().enumerate() {
            let table = limit.table();
            if !table.starts_with(&prefix) || !guard::plain_name(table) {
                return Some(format!("`{table}` cannot be a table of `{}`", self.name));
            }
            if let TableLimit::KeepNewest { order_by, .. } = limit
                && !guard::plain_name(order_by)
            {
                return Some(format!("`{order_by}` cannot be a column"));
            }
            if self.limits[..index]
                .iter()
                .any(|other| other.table() == table)
            {
                return Some(format!("`{table}` has two limits"));
            }
        }
        None
    }
}

/// A namespace this process only reads. It may belong to another process, if
/// all namespaces share one file.
#[derive(Clone, Debug)]
pub struct ReadOnly {
    pub name: &'static str,
    pub identity: &'static str,
    /// The schema versions this reader understands.
    pub versions: std::ops::RangeInclusive<u32>,
}
