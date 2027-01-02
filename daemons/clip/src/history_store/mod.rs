//! Serialized, bounded relational history storage. No history projection is cached.
#[expect(
    clippy::disallowed_methods,
    reason = "the archive of a history is a file of JSON lines, which has to outlive the types, until the state is moved (job 12)"
)]
mod archive;
mod contents;
mod database;
mod engine;
mod files;
mod panics;
mod prepared;
mod replacement;
mod schema;
mod search;
mod upgrade;
pub use archive::ImportReport;
pub use search::Search;
pub(crate) use search::searched_text;
#[cfg(test)]
mod tests;

use crate::{
    Config,
    backend::{BackendError, BackendResult, EntryTarget},
    model::{EntrySummary, HistoryPage, HistoryQuery},
};
use clip_api::params;
use contents::{Contents, same};
use database::Content;
use prepared::{Body, Prepared};
use shelllist_daemon_core::socket::Secret;
use std::{
    collections::HashSet,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
pub use replacement::Unfinished;
pub const QUEUE_CAPACITY: usize = 32;
pub const QUEUE_BYTE_BUDGET: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePolicy {
    pub admission: bool,
    pub max_entries: u32,
    pub max_favorites: u32,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
    /// Not a limit: whether the list leaves out the picture that came of an entry.
    pub collapse_self_echoes: bool,
}
impl StorePolicy {
    /// Whether the other one keeps and takes as much.
    pub fn same_limits(&self, other: &Self) -> bool {
        let of = |it: &Self| {
            (
                it.max_entries,
                it.max_favorites,
                it.max_entry_bytes,
                it.max_total_bytes,
            )
        };
        of(self) == of(other)
    }
    /// How many of so many entries and favourites are above the limits.
    pub fn excess(&self, (regular, favorites): (u64, u64)) -> u64 {
        regular.saturating_sub(self.max_entries.into())
            + favorites.saturating_sub(self.max_favorites.into())
    }
    /// Whether a history can have these limits. It can hold nothing, but not an unknown much.
    fn check(&self) -> BackendResult<()> {
        let fits = self.max_entries <= 100_000
            && self.max_favorites <= 10_000
            && (1..=MAX_ENTRY_BYTES).contains(&self.max_entry_bytes)
            && (1..=i64::MAX as u64).contains(&self.max_total_bytes);
        fits.then_some(())
            .ok_or_else(|| crate::backend::invalid_data("Invalid history retention policy"))
    }
}
impl Default for StorePolicy {
    fn default() -> Self {
        Self {
            admission: false,
            max_entries: 1000,
            max_favorites: 100,
            max_entry_bytes: 16 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            collapse_self_echoes: true,
        }
    }
}
#[derive(Debug)]
pub struct StoredEntry {
    pub summary: EntrySummary,
    /// Captured MIME, distinct from the UI's resolved semantic image/file MIME.
    pub mime: String,
    pub bytes: Secret<params::Content>,
}

impl StoredEntry {
    pub fn bytes(&self) -> &[u8] {
        self.bytes.reveal_secret().as_ref()
    }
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
    contents: Contents,
    recent: Mutex<search::Recent>,
    /// Every thread that searches has a clone.
    searching: Arc<()>,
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
        panics::keep_quiet();
        let path = path.to_owned();
        let (sender, receiver) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let (ready, initialized) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("clipboard-storage".into())
            .spawn(move || {
                let mut db = match database::Database::open(&path) {
                    Ok(db) => {
                        let _ = ready.send(Ok(db.contents()));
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
            .map_err(|_| BackendError::unavailable("History worker ended during startup"))?
        {
            Ok(contents) => Ok(Self {
                inner: Arc::new(Inner {
                    contents,
                    recent: Mutex::default(),
                    searching: Arc::default(),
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
    pub fn open_configured(config: &Config) -> BackendResult<Self> {
        Self::open(Self::configured_path(config)?)
    }
    pub fn configured_path(config: &Config) -> BackendResult<&Path> {
        let path = config.history.as_deref();
        path.ok_or_else(|| BackendError::unavailable("Clipboard data directory is unavailable"))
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
            return Err(BackendError::stopping("History storage is closed"));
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
        self.submit_or_wait(reservation, writes, false, f)
    }
    /// With `wait`, a full queue is waited for, not reported.
    fn submit_or_wait<T: Send + 'static>(
        &self,
        reservation: Reservation,
        writes: bool,
        wait: bool,
        f: impl FnOnce(&mut database::Database) -> BackendResult<T> + Send + 'static,
    ) -> BackendResult<T> {
        let changes = self.inner.changes.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |db| {
            let open = db.blocked.is_none();
            let result = db.run(f);
            // That it is closed now concerns whoever watches the history too.
            if writes || (open && db.blocked.is_some()) {
                changes.send_replace(());
            }
            drop(reservation);
            let _ = sender.send(result);
        });
        // Drop rejected jobs outside the mutex: their reservations acquire it.
        let sender = {
            let state = self
                .inner
                .submission
                .lock()
                .map_err(|_| BackendError::unavailable("History submission lock failed"))?;
            state.sender.clone()
        };
        let send = sender.map(|sender| {
            if wait {
                let sent = sender.send(job);
                sent.map_err(|error| mpsc::TrySendError::Disconnected(error.0))
            } else {
                sender.try_send(job)
            }
        });
        // A job that was never queued never ran: full and closed are definite.
        // Only shutdown clears the sender, so a disconnected receiver behind a
        // live sender means the worker died, possibly inside a transaction.
        match send {
            None => return Err(BackendError::stopping("History storage is closed")),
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
    /// For work in the background, which is not refused when there is much to do.
    fn call_patiently<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut database::Database) -> BackendResult<T> + Send + 'static,
    ) -> BackendResult<T> {
        self.submit_or_wait(self.reserve(0)?, false, true, f)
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
    /// A page of the history or, with a text, of a whole search for it. This waits for the
    /// end of the search; [`Self::search`] does not.
    pub fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        if searched_text(&query.query)?.is_empty() {
            return self.call(move |db| db.browse(&query));
        }
        loop {
            let search = self.search(&query.query, query.collapse_self_echoes)?;
            futures_lite::future::block_on(search.found(usize::MAX));
            // Otherwise the history has changed since, and is searched again.
            if let Some(page) = self.search_page(&search, query.offset, query.limit)? {
                return Ok(page.into_history(&query));
            }
        }
    }
    pub fn get(&self, id: &str, expected: Option<u64>) -> BackendResult<StoredEntry> {
        self.get_bytes(id, expected, None)
    }
    /// The entry with only the first `max_bytes` of its payload.
    pub fn get_prefix(&self, id: &str, max_bytes: usize) -> BackendResult<StoredEntry> {
        self.get_bytes(id, None, Some(max_bytes))
    }
    fn get_bytes(
        &self,
        id: &str,
        expected: Option<u64>,
        prefix: Option<usize>,
    ) -> BackendResult<StoredEntry> {
        validate_id(id)?;
        let id = id.to_owned();
        let (summary, mime, content) = self.call(move |db| db.get(&id, expected, prefix))?;
        let bytes = match content {
            Content::Bytes(bytes) => bytes,
            // Read here, not by the storage thread, and only once.
            Content::File(file) => {
                let length =
                    prefix.map_or(summary.byte_size, |most| summary.byte_size.min(most as u64));
                let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
                file.take(length)
                    .read_to_end(&mut bytes)
                    .map_err(crate::backend::operation_error)?;
                if bytes.len() as u64 != length {
                    return Err(crate::backend::invalid_data(
                        "Clipboard content file was cut short",
                    ));
                }
                bytes
            }
        };
        Ok(StoredEntry {
            summary,
            mime,
            bytes: Secret::new(bytes.into()),
        })
    }
    /// What lists show of an entry. Its content is not read.
    pub fn summary(&self, id: &str, expected: Option<u64>) -> BackendResult<EntrySummary> {
        validate_id(id)?;
        let id = id.to_owned();
        self.call(move |db| db.summary(&id, expected))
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
        let new = Prepared::new(mime, bytes);
        if !new.is_large() {
            let reservation = self.reserve(bytes.len())?;
            let body = Body::Row(bytes.to_vec());
            return self.submit(reservation, true, move |db| db.insert(&new, body));
        }
        // A large content is compared and written here, so that nobody waits for it.
        let new = Arc::new(new);
        let wanted = new.clone();
        if let Some((id, file)) = self.call(move |db| db.expect(&wanted))?
            && same(file, bytes)?
        {
            let known = new.clone();
            if let Some(summary) = self.call_mut(move |db| db.observe(&id, &known))? {
                return Ok(summary);
            }
        }
        let body = Body::File(self.inner.contents.write(bytes)?);
        self.call_mut(move |db| db.insert(&new, body))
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
        let new = Prepared::new(mime, bytes);
        let id = id.to_owned();
        if !new.is_large() {
            let reservation = self.reserve(bytes.len())?;
            let body = Body::Row(bytes.to_vec());
            return self.submit(reservation, true, move |db| {
                db.replace(&id, expected, &new, body)
            });
        }
        let (target, size) = (id.clone(), bytes.len());
        self.call(move |db| db.replaceable(&target, expected, size))?;
        let body = Body::File(self.inner.contents.write(bytes)?);
        self.call_mut(move |db| db.replace(&id, expected, &new, body))
    }
    /// Remove the files of contents that no entry has any more. An edit and a deletion commit
    /// without them.
    pub fn remove_doomed(&self) -> BackendResult<()> {
        self.call(|db| db.remove_doomed())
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
    /// Returns what is left all the same. After an error nothing is wiped, unless that is
    /// uncertain.
    pub fn wipe(&self) -> BackendResult<Vec<String>> {
        self.forget_searches();
        let wiped = self.call_mut(|db| db.wipe());
        // Again: until then a search could still begin and find something.
        self.forget_searches();
        wiped
    }
    /// What is still to be done of the last wipe, apart from the history itself.
    pub fn unfinished(&self) -> BackendResult<Option<Unfinished>> {
        self.call(|db| db.unfinished())
    }
    pub fn set_unfinished(&self, left: Option<Unfinished>) -> BackendResult<()> {
        self.call(move |db| db.set_unfinished(left))
    }
    pub fn shutdown(&self) -> BackendResult<()> {
        self.inner.shutdown()
    }
    /// Whether it was shut down. Any other failure may pass.
    pub fn is_closed(&self) -> bool {
        let state = self.inner.submission.lock();
        state.is_ok_and(|state| state.sender.is_none())
    }
    /// How many entries the new limits have removed.
    pub fn apply_policy(&self, policy: StorePolicy) -> BackendResult<u64> {
        // Recording is stopped and the limits are set through this, also when there is much
        // to do.
        self.submit_or_wait(self.reserve(0)?, true, true, move |db| {
            db.apply_policy(policy)
        })
    }
    /// How many entries there are that are no favourites, and how many that are.
    pub fn held(&self) -> BackendResult<(u64, u64)> {
        self.call_patiently(|db| Ok(db.held()))
    }
    #[cfg(test)]
    pub(crate) fn forget_limits(&self) -> BackendResult<()> {
        self.call_mut(|db| db.write("DELETE FROM effective_policy", ()))
    }
    pub fn policy(&self) -> BackendResult<StorePolicy> {
        self.call_patiently(|db| db.policy())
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
/// The longest name of an entry. The daemon gives shorter ones.
pub(crate) const MAX_ID_BYTES: usize = 128;

fn validate_id(id: &str) -> BackendResult<()> {
    if id.len() > MAX_ID_BYTES {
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
