//! Test-only failures for the location store: hook points in the
//! transaction and reopen path, and the real syscall backend with the WAL's
//! next write or sync failing.
use super::{LocationStore, Path, PathBuf};
use std::{
    io::ErrorKind,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use turso::core::{
    self, Buffer, Clock, Completion, CompletionError, IO, LimboError, MonotonicInstant, OpenFlags,
    WallClockInstant,
    io::{FileSyncType, SharedWalLockKind, SharedWalMappedRegion},
};

/// Where a hook makes the store fail, once per arming.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fault {
    /// COMMIT never runs (and fails as a full disk would): the write is lost.
    LostCommit,
    /// COMMIT succeeds, then a failure is reported: the write landed.
    LandedCommit,
    /// ROLLBACK after a failed statement fails without running.
    Rollback,
    /// Protecting the sidecars after a transaction fails.
    Sidecar,
    /// The next open or reopen fails.
    Reopen,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// Keyed by store root: every test has its own temporary directory.
static ARMED: Mutex<Vec<(PathBuf, Fault)>> = Mutex::new(Vec::new());
static DISKS: Mutex<Vec<(PathBuf, Arc<Disk>)>> = Mutex::new(Vec::new());

pub(crate) fn arm(root: &Path, fault: Fault) {
    locked(&ARMED).push((root.to_owned(), fault));
}

/// Whether `fault` is still armed, i.e. the store never reached it.
pub(crate) fn armed(root: &Path, fault: Fault) -> bool {
    locked(&ARMED)
        .iter()
        .any(|armed| armed == &(root.to_owned(), fault))
}

/// The error an armed `fault` injects here, disarming it.
pub(super) fn injected(root: &Path, fault: Fault) -> Option<anyhow::Error> {
    let mut armed = locked(&ARMED);
    let index = armed.iter().position(|(r, f)| r == root && *f == fault)?;
    armed.remove(index);
    Some(match fault {
        Fault::LostCommit => turso::Error::IoError(ErrorKind::StorageFull, "pwritev").into(),
        Fault::LandedCommit => turso::Error::IoError(ErrorKind::Other, "sync").into(),
        Fault::Rollback => anyhow::anyhow!("injected rollback failure"),
        Fault::Sidecar => anyhow::anyhow!("injected sidecar failure"),
        Fault::Reopen => anyhow::anyhow!("injected reopen failure"),
    })
}

impl LocationStore {
    /// Let the next call reopen an unavailable store without waiting.
    pub(crate) async fn expire_retry(&self) {
        self.call(|worker| worker.retry_at = Instant::now())
            .await
            .unwrap();
    }
}

/// What the WAL's next write or sync does instead of reaching the disk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Wal {
    /// `pwrite`/`pwritev` fail with ENOSPC, before any byte is written.
    NoSpace,
    /// `fsync` fails with EIO after the frames were written.
    SyncFails,
}

/// Turso's own syscall backend for one store, failing the WAL on request.
/// Every open of the store, reopens included, goes through it.
pub(crate) struct Disk {
    inner: core::UnixIO,
    next: Arc<Mutex<Option<Wal>>>,
}

impl Disk {
    /// Install it for the store under `root`; do this before the store opens.
    pub(crate) fn install(root: &Path) -> Arc<Self> {
        let disk = Arc::new(Self {
            inner: core::UnixIO::new().unwrap(),
            next: Arc::default(),
        });
        locked(&DISKS).push((root.to_owned(), Arc::clone(&disk)));
        disk
    }

    pub(crate) fn fail_next(&self, fault: Wal) {
        *locked(&self.next) = Some(fault);
    }

    /// Whether the armed failure is still waiting for the WAL.
    pub(crate) fn pending(&self) -> bool {
        locked(&self.next).is_some()
    }
}

pub(super) fn io(root: &Path) -> Option<Arc<dyn IO>> {
    let disks = locked(&DISKS);
    let (_, disk) = disks.iter().find(|(r, _)| r == root)?;
    Some(Arc::clone(disk) as Arc<dyn IO>)
}

impl Clock for Disk {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }
    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for Disk {
    fn open_file(
        &self,
        path: &str,
        flags: OpenFlags,
        direct: bool,
    ) -> core::Result<Arc<dyn core::File>> {
        let file = self.inner.open_file(path, flags, direct)?;
        Ok(if path.ends_with("-wal") {
            Arc::new(WalFile {
                inner: file,
                next: Arc::clone(&self.next),
            })
        } else {
            file
        })
    }
    fn open_shared_wal_file(&self, path: &str) -> core::Result<Arc<dyn core::File>> {
        self.inner.open_shared_wal_file(path)
    }
    fn remove_file(&self, path: &str) -> core::Result<()> {
        self.inner.remove_file(path)
    }
    fn supports_shared_wal_coordination(&self) -> bool {
        self.inner.supports_shared_wal_coordination()
    }
    fn step(&self) -> core::Result<()> {
        self.inner.step()
    }
}

struct WalFile {
    inner: Arc<dyn core::File>,
    next: Arc<Mutex<Option<Wal>>>,
}

impl WalFile {
    /// Fail as the syscall backend does (`io_error`), if `fault` is armed.
    fn fail(&self, fault: Wal, kind: ErrorKind, op: &'static str) -> core::Result<()> {
        let mut next = locked(&self.next);
        if *next != Some(fault) {
            return Ok(());
        }
        *next = None;
        Err(LimboError::CompletionError(CompletionError::IOError(
            kind, op,
        )))
    }
}

impl core::File for WalFile {
    fn lock_file(&self, exclusive: bool) -> core::Result<()> {
        self.inner.lock_file(exclusive)
    }
    fn unlock_file(&self) -> core::Result<()> {
        self.inner.unlock_file()
    }
    fn pread(&self, pos: u64, c: Completion) -> core::Result<Completion> {
        self.inner.pread(pos, c)
    }
    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> core::Result<Completion> {
        self.fail(Wal::NoSpace, ErrorKind::StorageFull, "pwrite")?;
        self.inner.pwrite(pos, buffer, c)
    }
    fn pwritev(
        &self,
        pos: u64,
        buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> core::Result<Completion> {
        self.fail(Wal::NoSpace, ErrorKind::StorageFull, "pwritev")?;
        self.inner.pwritev(pos, buffers, c)
    }
    fn sync(&self, c: Completion, sync_type: FileSyncType) -> core::Result<Completion> {
        self.fail(Wal::SyncFails, ErrorKind::Other, "sync")?;
        self.inner.sync(c, sync_type)
    }
    fn size(&self) -> core::Result<u64> {
        self.inner.size()
    }
    fn truncate(&self, len: u64, c: Completion) -> core::Result<Completion> {
        self.inner.truncate(len, c)
    }
    fn shared_wal_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> core::Result<()> {
        self.inner.shared_wal_lock_byte(offset, exclusive, kind)
    }
    fn shared_wal_try_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> core::Result<bool> {
        self.inner.shared_wal_try_lock_byte(offset, exclusive, kind)
    }
    fn shared_wal_unlock_byte(&self, offset: u64, kind: SharedWalLockKind) -> core::Result<()> {
        self.inner.shared_wal_unlock_byte(offset, kind)
    }
    fn shared_wal_set_len(&self, len: u64) -> core::Result<()> {
        self.inner.shared_wal_set_len(len)
    }
    fn shared_wal_map(
        &self,
        offset: u64,
        len: usize,
    ) -> core::Result<Box<dyn SharedWalMappedRegion>> {
        self.inner.shared_wal_map(offset, len)
    }
}
