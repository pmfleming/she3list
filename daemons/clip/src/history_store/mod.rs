//! Serialized, bounded relational history storage. No history projection is cached.
mod archive;
mod database;
pub use archive::ImportReport;
mod schema;
#[cfg(test)]
mod tests;

use crate::{
    backend::{BackendError, BackendResult, EntryTarget},
    model::{EntrySummary, HistoryPage, HistoryQuery},
};
use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
pub const QUEUE_CAPACITY: usize = 32;
pub const QUEUE_BYTE_BUDGET: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePolicy {
    pub admission: bool,
    pub max_entries: u32,
    pub max_favorites: u32,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}
impl Default for StorePolicy {
    fn default() -> Self {
        Self {
            admission: false,
            max_entries: 1000,
            max_favorites: 100,
            max_entry_bytes: 16 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone)]
pub struct StoredEntry {
    pub summary: EntrySummary,
    /// Captured MIME, distinct from the UI's resolved semantic image/file MIME.
    pub mime: String,
    pub bytes: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactRecord {
    pub path: PathBuf,
    pub source_entry_id: String,
    pub image_identity: String,
    pub created_at: u64,
    pub device: u64,
    pub inode: u64,
    pub owner: u32,
}
impl ArtifactRecord {
    /// Whether `metadata` is still the exact regular file this record registered.
    pub fn describes(&self, metadata: &std::fs::Metadata) -> bool {
        metadata.is_file()
            && metadata.dev() == self.device
            && metadata.ino() == self.inode
            && metadata.uid() == self.owner
    }
}
/// Effective user ID: the only owner history files and directories may have.
pub(crate) fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineEchoRecord {
    pub source_entry_id: String,
    pub image_identity: String,
    pub created_at: u64,
}

type Job = Box<dyn FnOnce(&mut database::Database) + Send>;
struct Submission {
    sender: Option<mpsc::SyncSender<Job>>,
    bytes: usize,
}
struct Inner {
    submission: Arc<Mutex<Submission>>,
    /// Signalled after every write attempt and on shutdown, so observers can
    /// re-read the revision instead of polling it.
    changes: tokio::sync::watch::Sender<()>,
    worker: Mutex<Option<thread::JoinHandle<BackendResult<()>>>>,
    shutdown_error: Mutex<Option<(crate::backend::BackendErrorKind, String)>>,
}
#[derive(Clone)]
pub struct HistoryStore {
    inner: Arc<Inner>,
}
struct Reservation {
    submission: Arc<Mutex<Submission>>,
    bytes: usize,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut state) = self.submission.lock() {
            state.bytes -= self.bytes;
        }
    }
}
impl Inner {
    fn shutdown(&self) -> BackendResult<()> {
        // Serialize joins as well as closure so every shutdown caller waits for checkpoint.
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| BackendError::unavailable("History worker lock failed"))?;
        self.submission
            .lock()
            .map_err(|_| BackendError::unavailable("History submission lock failed"))?
            .sender
            .take();
        self.changes.send_replace(());
        if let Some((kind, message)) = self
            .shutdown_error
            .lock()
            .map_err(|_| BackendError::unavailable("History shutdown status lock failed"))?
            .as_ref()
        {
            return Err(BackendError::new(*kind, message.clone()));
        }
        let result = match worker.take() {
            Some(worker) => worker
                .join()
                .unwrap_or_else(|_| Err(BackendError::unavailable("History worker failed"))),
            None => Ok(()),
        };
        if let Err(error) = &result {
            *self
                .shutdown_error
                .lock()
                .map_err(|_| BackendError::unavailable("History shutdown status lock failed"))? =
                Some((error.kind, error.to_string()));
        }
        result
    }
}
impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
impl HistoryStore {
    pub fn open(path: &Path) -> BackendResult<Self> {
        let path = path.to_owned();
        let (sender, receiver) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let (ready, initialized) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("clipboard-storage".into())
            .spawn(move || {
                let mut db = match database::Database::open(&path) {
                    Ok(db) => {
                        let _ = ready.send(Ok(()));
                        db
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return Ok(());
                    }
                };
                for job in receiver {
                    job(&mut db);
                }
                db.shutdown()
            })
            .map_err(crate::backend::operation_error)?;
        match initialized
            .recv()
            .map_err(|_| BackendError::unavailable("History worker failed during startup"))?
        {
            Ok(()) => Ok(Self {
                inner: Arc::new(Inner {
                    submission: Arc::new(Mutex::new(Submission {
                        sender: Some(sender),
                        bytes: 0,
                    })),
                    changes: tokio::sync::watch::Sender::new(()),
                    worker: Mutex::new(Some(worker)),
                    shutdown_error: Mutex::new(None),
                }),
            }),
            Err(error) => {
                let _ = worker.join();
                Err(error)
            }
        }
    }
    pub fn open_default() -> BackendResult<Self> {
        Self::open(&Self::default_path()?)
    }
    pub fn default_path() -> BackendResult<PathBuf> {
        let root = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".local/share"))
            })
            .ok_or_else(|| BackendError::unavailable("Clipboard data directory is unavailable"))?;
        Ok(root.join("clip-daemon/history/history.db"))
    }
    /// Move an unowned store aside (it is kept, not deleted) so the next open
    /// starts fresh. Returns where the old store went, if there was one.
    pub fn reset(path: &Path) -> BackendResult<Option<PathBuf>> {
        database::reset(path)
    }
    // Reserve before copying caller payloads. Both queued and executing input bytes count.
    fn reserve(&self, bytes: usize) -> BackendResult<Reservation> {
        let mut state = self
            .inner
            .submission
            .lock()
            .map_err(|_| BackendError::unavailable("History submission lock failed"))?;
        if state.sender.is_none() {
            return Err(BackendError::unavailable("History storage is closed"));
        }
        if bytes > QUEUE_BYTE_BUDGET.saturating_sub(state.bytes) {
            return Err(BackendError::unavailable(
                "History input byte budget exhausted",
            ));
        }
        state.bytes += bytes;
        Ok(Reservation {
            submission: self.inner.submission.clone(),
            bytes,
        })
    }
    fn submit<T: Send + 'static>(
        &self,
        reservation: Reservation,
        writes: bool,
        f: impl FnOnce(&mut database::Database) -> BackendResult<T> + Send + 'static,
    ) -> BackendResult<T> {
        let changes = writes.then(|| self.inner.changes.clone());
        let (sender, receiver) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |db| {
            let result = if db.blocked {
                Err(BackendError::uncertain(
                    "History storage is fenced; restart required",
                ))
            } else {
                f(db)
            };
            if let Some(changes) = changes {
                changes.send_replace(());
            }
            drop(reservation);
            let _ = sender.send(result);
        });
        // Drop rejected jobs outside the mutex: their reservations acquire it.
        let send = {
            let state = self
                .inner
                .submission
                .lock()
                .map_err(|_| BackendError::unavailable("History submission lock failed"))?;
            state.sender.as_ref().map(|sender| sender.try_send(job))
        };
        // A job that was never queued never ran: full and closed are definite.
        // Only shutdown clears the sender, so a disconnected receiver behind a
        // live sender means the worker died, possibly inside a transaction.
        match send {
            None => return Err(BackendError::unavailable("History storage is closed")),
            Some(Err(mpsc::TrySendError::Full(_))) => {
                return Err(BackendError::unavailable("History queue is full"));
            }
            Some(Err(mpsc::TrySendError::Disconnected(_))) => {
                return Err(BackendError::uncertain("History worker stopped"));
            }
            Some(Ok(())) => {}
        }
        // A queued job that never replied was dropped by a panicking worker.
        receiver
            .recv()
            .map_err(|_| BackendError::uncertain("History worker stopped"))?
    }
    fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut database::Database) -> BackendResult<T> + Send + 'static,
    ) -> BackendResult<T> {
        self.submit(self.reserve(0)?, false, f)
    }
    fn call_mut<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut database::Database) -> BackendResult<T> + Send + 'static,
    ) -> BackendResult<T> {
        self.submit(self.reserve(0)?, true, f)
    }
    /// Wakes after each write attempt and on shutdown; read the revision to learn more.
    pub fn subscribe_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.inner.changes.subscribe()
    }
    pub fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        if query.query.len() > crate::backend::MAX_QUERY_BYTES {
            return Err(crate::backend::invalid_data("Search query is too long"));
        }
        self.call(move |db| db.query(query))
    }
    pub fn get(&self, id: &str, expected: Option<u64>) -> BackendResult<StoredEntry> {
        validate_id(id)?;
        let id = id.to_owned();
        self.call(move |db| db.get(&id, expected))
    }
    /// The entry with only the first `max_bytes` of its payload.
    pub fn get_prefix(&self, id: &str, max_bytes: usize) -> BackendResult<StoredEntry> {
        validate_id(id)?;
        let id = id.to_owned();
        self.call(move |db| db.get_prefix(&id, max_bytes))
    }
    /// Revision-only action validation never materializes a potentially large BLOB.
    pub fn entry_revision(&self, id: &str) -> BackendResult<u64> {
        let id = id.to_owned();
        self.call(move |db| Ok(db.summary(&id, None)?.revision))
    }
    pub fn revision(&self) -> BackendResult<u64> {
        self.call(|db| db.revision())
    }
    pub fn insert(&self, mime: &str, bytes: &[u8]) -> BackendResult<EntrySummary> {
        validate_input(mime, bytes)?;
        let reservation = self.reserve(bytes.len())?;
        let (mime, bytes) = (mime.to_owned(), bytes.to_vec());
        self.submit(reservation, true, move |db| db.insert(&mime, &bytes))
    }
    pub fn replace(
        &self,
        id: &str,
        expected: u64,
        mime: &str,
        bytes: &[u8],
    ) -> BackendResult<EntrySummary> {
        validate_id(id)?;
        validate_input(mime, bytes)?;
        let reservation = self.reserve(bytes.len())?;
        let (id, mime, bytes) = (id.to_owned(), mime.to_owned(), bytes.to_vec());
        self.submit(reservation, true, move |db| {
            db.replace(&id, expected, &mime, &bytes)
        })
    }
    pub fn favorite(&self, id: &str, expected: u64, value: bool) -> BackendResult<()> {
        validate_id(id)?;
        let id = id.to_owned();
        self.call_mut(move |db| db.favorite(&id, expected, value))
    }
    pub fn remove_many(&self, targets: &[EntryTarget]) -> BackendResult<()> {
        if targets.len() > 10_000 {
            return Err(crate::backend::invalid_data("Too many delete targets"));
        }
        for target in targets {
            validate_id(&target.opaque_id)?;
        }
        let reservation = self.reserve(
            targets
                .iter()
                .map(|target| target.opaque_id.len() + std::mem::size_of::<EntryTarget>())
                .sum(),
        )?;
        let targets = targets.to_vec();
        self.submit(reservation, true, move |db| db.remove_many(&targets))
    }
    /// An existing entry was published to the clipboard: mark it current and newest.
    pub fn promote(&self, id: &str) -> BackendResult<()> {
        validate_id(id)?;
        let id = id.to_owned();
        self.call_mut(move |db| db.promote(&id))
    }
    /// The clipboard now holds content that history does not record.
    pub fn clear_current(&self) -> BackendResult<()> {
        self.call_mut(|db| db.clear_current())
    }
    pub fn wipe(&self) -> BackendResult<()> {
        self.call_mut(|db| db.wipe())
    }
    pub fn shutdown(&self) -> BackendResult<()> {
        self.inner.shutdown()
    }
    pub fn apply_policy(&self, policy: StorePolicy) -> BackendResult<()> {
        self.call_mut(move |db| db.apply_policy(policy))
    }
    pub fn policy(&self) -> BackendResult<StorePolicy> {
        self.call(|db| db.policy())
    }
    pub fn artifact_get(&self, path: impl AsRef<Path>) -> BackendResult<Option<ArtifactRecord>> {
        validate_path(path.as_ref())?;
        let path = path
            .as_ref()
            .to_str()
            .ok_or_else(|| crate::backend::invalid_data("Artifact path must be UTF-8"))?
            .to_owned();
        self.call(move |db| db.artifact_get(&path))
    }
    pub fn artifact_candidates(
        &self,
        before: u64,
        limit: usize,
    ) -> BackendResult<Vec<ArtifactRecord>> {
        self.call(move |db| db.artifact_candidates(before, limit))
    }
    pub fn artifacts(&self) -> BackendResult<Vec<ArtifactRecord>> {
        self.call(|db| db.artifacts())
    }
    pub fn register_artifact(&self, record: ArtifactRecord) -> BackendResult<()> {
        validate_path(&record.path)?;
        validate_identity(&record.source_entry_id, &record.image_identity)?;
        let reservation = self.reserve(
            record.path.as_os_str().len()
                + record.source_entry_id.len()
                + record.image_identity.len(),
        )?;
        self.submit(reservation, true, move |db| db.register_artifact(record))
    }
    pub fn forget_artifact(&self, path: &Path) -> BackendResult<()> {
        validate_path(path)?;
        let path = path.to_owned();
        self.call_mut(move |db| db.forget_artifact(&path))
    }
    pub fn artifact_references(&self) -> BackendResult<HashSet<PathBuf>> {
        self.call(|db| db.artifact_references())
    }
    pub fn inline_echoes(&self) -> BackendResult<Vec<InlineEchoRecord>> {
        self.call(|db| db.inline_echoes())
    }
    pub fn register_inline_echo(&self, record: InlineEchoRecord) -> BackendResult<()> {
        validate_identity(&record.source_entry_id, &record.image_identity)?;
        self.call_mut(move |db| db.register_inline_echo(record))
    }
    pub fn clear_inline_echoes(&self) -> BackendResult<()> {
        self.call_mut(|db| db.clear_inline_echoes())
    }
}
fn validate_id(id: &str) -> BackendResult<()> {
    if id.len() > 128 {
        return Err(crate::backend::invalid_data(
            "Clipboard entry ID is too long",
        ));
    }
    Ok(())
}
fn validate_identity(source_entry_id: &str, image_identity: &str) -> BackendResult<()> {
    validate_id(source_entry_id)?;
    if image_identity.len() > 256 {
        return Err(crate::backend::invalid_data(
            "Artifact identity is too long",
        ));
    }
    Ok(())
}
fn validate_path(path: &Path) -> BackendResult<()> {
    if path.as_os_str().len() > 32768 {
        return Err(crate::backend::invalid_data("Artifact path is too long"));
    }
    Ok(())
}
fn validate_input(mime: &str, bytes: &[u8]) -> BackendResult<()> {
    if mime.len() > 255 || mime.contains('\0') || bytes.len() as u64 > MAX_ENTRY_BYTES {
        return Err(crate::backend::invalid_data(
            "Clipboard input exceeds storage limits",
        ));
    }
    Ok(())
}
