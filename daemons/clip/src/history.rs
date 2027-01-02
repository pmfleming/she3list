//! Clipboard actions backed exclusively by the bounded relational history worker.
use crate::{
    Config,
    backend::{
        BackendError, BackendErrorKind, BackendMutation, BackendResult, ClipboardBackend,
        EntryTarget, FileSelection, HistoryQuery, ScreenshotRegion, invalid_data,
        operation_error as operation_failed,
    },
    history_store::{HistoryStore, Search, StoredEntry, searched_text},
    model::{
        BackendStatus, EntryDetails, EntryThumbnail, HistoryPage, OperationKind, OperationResult,
        ReplacementResult, SearchPage, SearchRequest,
    },
    selection::{SelectionService, secret},
};
use async_trait::async_trait;
use clip_api::params::{Content, FilePath};
use shelllist_daemon_core::socket::Secret;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::broadcast,
    task::spawn_blocking,
    time::{Instant, timeout_at},
};
use url::Url;
mod artifacts;
mod capture;
pub(crate) mod content;
mod mutation;
mod operation;
mod screenshot;
use artifacts::ArtifactRegistry;
use operation::Operations;
const MAX_DETAILS_BYTES: usize = 256 * 1024;
/// How long a page of a running search waits to be full.
const PATIENCE: Duration = Duration::from_millis(250);

/// Single-call reads need no backend transaction: the storage worker already
/// serializes them against writes, each returning one consistent snapshot.
macro_rules! run_read {
    ($source:expr, $method:ident($($argument:expr),* $(,)?)) => {{
        let backend = $source.clone();
        run_blocking(move || {
            backend.ensure_running()?;
            backend.$method($($argument),*)
        }).await
    }};
}

macro_rules! run_backend {
    ($source:expr, $method:ident($($argument:expr),* $(,)?)) => {{
        let backend = $source.clone();
        run_blocking(move || {
            let _transaction = backend.transaction.lock().map_err(|_| lock_error())?;
            backend.ensure_running()?;
            backend.$method($($argument),*)
        }).await
    }};
}

/// The last search of each caller, which ends the one before. The daemon counts the requests
/// itself: the generation is the caller's own number, and may begin again at any time.
#[derive(Default)]
struct Searches {
    turns: u64,
    last: HashMap<String, LastSearch>,
}
#[derive(Default)]
struct LastSearch {
    turn: u64,
    text: String,
    search: Option<Search>,
}

impl Searches {
    /// `owner` asks for something. Until there is a search for it, the one before is kept, as
    /// it may be the same. A page that is not the first of its text may come late, when the
    /// owner wants another text already. That gets no turn and ends nothing.
    fn arrived(&mut self, owner: &str, query: &HistoryQuery) -> Option<u64> {
        let text = query.query.trim();
        let last = self.last.entry(owner.to_owned()).or_default();
        if query.offset > 0 && last.turn > 0 && last.text != text {
            return None;
        }
        self.turns += 1;
        last.turn = self.turns;
        text.clone_into(&mut last.text);
        Some(self.turns)
    }

    /// Keep the search of that request, unless another one has arrived since, or the owner is
    /// gone.
    fn keep(&mut self, owner: &str, turn: u64, search: Search) {
        if let Some(last) = self.last.get_mut(owner)
            && last.turn == turn
        {
            last.search = Some(search);
        }
    }

    #[cfg(test)]
    fn of(&self, owner: &str) -> Option<Search> {
        self.last.get(owner)?.search.clone()
    }
}

#[derive(Clone, Default)]
pub struct HistoryBackend {
    config: Arc<Config>,
    transaction: Arc<Mutex<()>>,
    operation_gate: Arc<tokio::sync::Mutex<()>>,
    closed: Arc<AtomicBool>,
    /// `None` if the history is damaged, and for a detached backend (tests of
    /// operations/selection); it never falls back to opening the user's real history.
    storage: Option<HistoryStore>,
    /// Why there is no history.
    damage: Option<Arc<str>>,
    operations: Arc<Operations>,
    active_artifact: Arc<Mutex<Option<PathBuf>>>,
    selection: SelectionService,
    /// There may be something on the clipboard from before the last wipe.
    uncleared: Arc<AtomicBool>,
    searches: Arc<Mutex<Searches>>,
}

impl HistoryBackend {
    pub fn open(config: &Config) -> BackendResult<Self> {
        let backend = Self {
            config: Arc::new(config.clone()),
            operations: Arc::new(Operations::new(config.image_editor.clone())),
            ..Self::from_store(HistoryStore::open_configured(config)?)
        };
        // Copies of contents that a crash left, perhaps in the middle of a wipe.
        if let Err(error) = backend.remove_leftovers() {
            tracing::warn!(%error, "Files of an earlier run could not be removed");
        }
        if let Err(error) = backend.finish_wipe() {
            tracing::warn!(%error, "A wipe that was cut off is not finished");
        }
        Ok(backend)
    }

    /// For a history that is damaged: everything that needs none works, everything else is
    /// refused with the reason, and no file of the history is touched.
    pub fn without_history(config: &Config, damage: &BackendError) -> Self {
        Self {
            config: Arc::new(config.clone()),
            operations: Arc::new(Operations::new(config.image_editor.clone())),
            damage: Some(damage.to_string().into()),
            ..Self::default()
        }
    }

    fn ensure_running(&self) -> BackendResult<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(BackendError::stopping("Clipboard backend is shut down"));
        }
        Ok(())
    }

    pub async fn shutdown(&self) -> BackendResult<()> {
        let now = Instant::now();
        let (held, closed) = (Duration::from_secs(20), Duration::from_secs(26));
        self.shutdown_by(now + held, now + closed).await
    }

    /// Waits until `held` for whoever works with the history, and closes it then all the same:
    /// what is not written by then is refused. It is back at `closed`, with an error if
    /// something was still going on. What was written is safe in any case.
    pub async fn shutdown_by(&self, held: Instant, closed: Instant) -> BackendResult<()> {
        let quiet = async {
            let gate = self.operation_gate.lock().await;
            self.closed.store(true, Ordering::SeqCst);
            self.operations.stop().await.map(|()| gate)
        };
        // Nothing new begins while this is held.
        let quiet = timeout_at(held, quiet)
            .await
            .unwrap_or_else(|_| Err(BackendError::unavailable("An operation does not end")));
        self.closed.store(true, Ordering::SeqCst);
        self.searches().last.clear();
        let backend = self.clone();
        let closing = run_blocking(move || {
            let transaction = lock_by(&backend.transaction, held);
            // Worker shutdown closes submissions, drains accepted requests,
            // persists closed admission and checkpoints. It is idempotent.
            let closed = backend.storage.as_ref().map_or(Ok(()), |it| it.shutdown());
            let held = || BackendError::unavailable("Work on the history does not end");
            closed.and(transaction.map(drop).ok_or_else(held))
        });
        let closed = timeout_at(closed, closing).await.unwrap_or_else(|_| {
            Err(BackendError::unavailable(
                "The history could not be closed in time",
            ))
        });
        closed.and(quiet.map(drop))
    }

    /// Without any folder for files: thumbnails, edits and files of images are refused.
    pub fn from_store(store: HistoryStore) -> Self {
        Self {
            storage: Some(store),
            ..Self::default()
        }
    }

    pub fn store(&self) -> BackendResult<HistoryStore> {
        self.storage
            .clone()
            .ok_or_else(|| match &self.damage {
                Some(damage) => BackendError::damaged(format!(
                    "The clipboard history is damaged. Nothing is recorded, and nothing was changed: {damage}"
                )),
                None => BackendError::unavailable("No history store is attached"),
            })
    }

    fn artifact_registry(&self) -> BackendResult<ArtifactRegistry> {
        Ok(ArtifactRegistry::new(
            self.store()?,
            self.config.generated_images.clone(),
            self.active_artifact.clone(),
        ))
    }

    fn selected(&self, id: &str, expected: Option<u64>) -> BackendResult<StoredEntry> {
        self.store()?.get(id, expected)
    }

    fn change_token_sync(&self) -> BackendResult<u64> {
        self.store()?.revision()
    }

    fn browse_sync(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        // SQL pages before returning metadata; there is no full-history cache.
        self.store()?.query(query)
    }

    fn search_sync(&self, query: &HistoryQuery) -> BackendResult<Search> {
        self.store()?
            .search(&query.query, query.collapse_self_echoes)
    }

    /// The page of `query` once the search has filled it, or when `patience` ends.
    /// Dropping the future gives up the search, unless `keep` has taken it.
    async fn search_results(
        &self,
        query: HistoryQuery,
        patience: Duration,
        keep: impl Fn(Search) + Send + Sync,
        wanted: usize,
    ) -> BackendResult<SearchPage> {
        let query = Arc::new(query);
        loop {
            let asked = query.clone();
            let search = run_read!(self, search_sync(&asked))?;
            keep(search.clone());
            let _ = tokio::time::timeout(patience, search.found(wanted)).await;
            let asked = query.clone();
            // Without a page the history has changed since, and is searched again.
            if let Some(page) = run_read!(self, search_page_sync(&search, &asked))? {
                return Ok(page);
            }
        }
    }

    fn search_page_sync(
        &self,
        search: &Search,
        query: &HistoryQuery,
    ) -> BackendResult<Option<SearchPage>> {
        self.store()?.search_page(search, query.offset, query.limit)
    }

    #[cfg(test)]
    pub(crate) fn kept_search(&self, owner: &str) -> Option<Search> {
        self.searches().of(owner)
    }

    fn searches(&self) -> MutexGuard<'_, Searches> {
        let searches = self.searches.lock();
        searches.unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn reconcile_artifacts(&self, grace: Duration) -> BackendResult<usize> {
        let thumbnails = self.remove_lost_thumbnails();
        thumbnails.and(self.artifact_registry()?.reconcile(grace))
    }

    /// Remove generated files that history no longer references. Runs after
    /// history changes, and once more after the grace period that protects
    /// newly generated files, instead of on every query.
    pub async fn maintain_artifacts(self) {
        self.maintain(artifacts::GRACE).await;
    }
    async fn maintain(self, grace: Duration) {
        let Ok(store) = self.store() else { return };
        let mut changes = store.subscribe_changes();
        let later = || tokio::time::Instant::now() + grace + Duration::from_secs(1);
        // At the start too: a wipe that was killed may have left a file just generated.
        let mut again = Some(later());
        loop {
            match run_backend!(self, reconcile_artifacts(grace)) {
                Ok(_) => {}
                Err(_) if store.is_closed() => return,
                Err(error) => {
                    tracing::warn!(%error, "Generated-file reconciliation failed");
                    if error.kind == BackendErrorKind::Unavailable {
                        again = Some(later());
                    }
                }
            }
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() { return; }
                    again = Some(later());
                }
                () = tokio::time::sleep_until(again.unwrap_or_else(later)), if again.is_some() => {
                    again = None;
                }
            }
        }
    }

    fn details_sync(&self, id: &str, max_text_bytes: usize) -> BackendResult<EntryDetails> {
        // One byte past the window is enough for entry_details to detect truncation.
        let window = max_text_bytes.min(MAX_DETAILS_BYTES).saturating_add(1);
        let stored = self.store()?.get_prefix(id, window)?;
        Ok(content::entry_details(stored, max_text_bytes))
    }

    fn revision_sync(&self, id: &str) -> BackendResult<u64> {
        self.store()?.entry_revision(id)
    }

    fn mutate_sync(
        &self,
        id: &str,
        expected: Option<u64>,
        mutation: BackendMutation,
    ) -> BackendResult<OperationResult> {
        mutation.require_revision(expected)?;
        match mutation {
            BackendMutation::Restore { max_bytes } => self.restore_entry(id, expected, max_bytes),
            BackendMutation::ImageAsFile { max_bytes } => {
                self.save_image_file(id, expected, max_bytes)
            }
            BackendMutation::Remove => self.remove_entry(id, expected),
            BackendMutation::SetFavorite(value) => self.move_entry(id, expected, value),
            BackendMutation::Wipe => self.wipe_entries(),
            BackendMutation::Cleanup => self.cleanup_artifacts(),
            BackendMutation::Annotate { .. } => Err(BackendError::new(
                BackendErrorKind::OperationFailed,
                "External editing must be started asynchronously",
            )),
        }
    }

    fn replace_sync(
        &self,
        id: &str,
        expected: u64,
        mime: &str,
        value: &[u8],
    ) -> BackendResult<ReplacementResult> {
        let summary = self.store()?.replace(id, expected, mime, value)?;
        let left = self.remove_former();
        let details = content::entry_details(
            StoredEntry {
                summary: summary.clone(),
                mime: mime.to_owned(),
                bytes: secret(value),
            },
            MAX_DETAILS_BYTES,
        );
        let publication = self.restore_entry(
            &summary.id,
            Some(summary.revision),
            MAX_DETAILS_BYTES as u64,
        );
        let (selection_published, mut publication_message) = match publication {
            Ok(_) => (true, "Replacement published to the clipboard".to_owned()),
            Err(error) => (
                false,
                format!("Replacement committed, but clipboard publication failed: {error}"),
            ),
        };
        publication_message += &format!(". {}", clip_api::LEFT_AFTER_EDITING);
        if let Some(left) = left {
            publication_message += &format!(" {left}");
        }
        Ok(ReplacementResult {
            entry: details,
            selection_published,
            publication_message,
        })
    }

    fn publish_sync(
        &self,
        mime: &str,
        bytes: Secret<Content>,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        if bytes.reveal_secret().as_ref().is_empty() {
            return Err(invalid_data(
                "Published clipboard content must not be empty",
            ));
        }
        self.selection.publish(mime, bytes, max_bytes)?;
        self.selection_changed()?;
        Ok(crate::model::completed(
            OperationKind::Publish,
            "Content published to the Wayland clipboard",
        ))
    }

    fn publish_sensitive_sync(
        &self,
        text: Secret<String>,
        seconds: u16,
    ) -> BackendResult<OperationResult> {
        // Never insert, stage to disk, or fall back to an ordinary publisher.
        self.selection.publish_sensitive(text, seconds)?;
        // The clipboard no longer holds any history entry.
        if let Err(error) = self.store().and_then(|store| store.clear_current()) {
            tracing::warn!(%error, "Current entry could not be cleared");
        }
        Ok(crate::model::completed(
            OperationKind::PublishSensitive,
            "Sensitive content copied without history",
        ))
    }

    fn publish_files_sync(
        &self,
        selection: FileSelection,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let count = selection.paths.len();
        self.selection.publish_files(
            selection.operation,
            encode_file_uris(&selection.paths)?,
            max_bytes,
        )?;
        self.selection_changed()?;
        Ok(crate::model::completed(
            OperationKind::PublishFiles,
            &format!(
                "Mirrored {count} {} to the clipboard",
                if count == 1 { "file" } else { "files" }
            ),
        ))
    }
}

#[async_trait]
impl ClipboardBackend for HistoryBackend {
    fn active_operations(&self) -> BackendResult<HashSet<String>> {
        self.operations.active_ids()
    }
    fn operation_events(&self) -> broadcast::Receiver<OperationResult> {
        self.operations.subscribe()
    }
    fn operation_status(&self, id: &str) -> BackendResult<Option<OperationResult>> {
        self.operations.status(id)
    }
    async fn status(&self) -> BackendStatus {
        let backend = self.clone();
        let result = run_blocking(move || backend.store()?.revision()).await;
        BackendStatus {
            available: result.is_ok(),
            engine: "turso".into(),
            detail: result.map_or_else(|error| error.to_string(), |_| "database-readable".into()),
        }
    }
    fn history_changes(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        if self.damage.is_some() {
            // It stays as it is, so there is nothing to look for again and again.
            return Some(tokio::sync::watch::channel(()).1);
        }
        self.store().ok().map(|store| store.subscribe_changes())
    }
    async fn change_token(&self) -> BackendResult<u64> {
        run_read!(self, change_token_sync())
    }
    async fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        if searched_text(&query.query)?.is_empty() {
            return run_read!(self, browse_sync(query));
        }
        let page = self.search_results(query.clone(), Duration::MAX, drop, usize::MAX);
        Ok(page.await?.into_history(&query))
    }
    async fn search(&self, request: SearchRequest) -> BackendResult<SearchPage> {
        let SearchRequest { owner, query } = request;
        if searched_text(&query.query)?.is_empty() {
            if let Some(owner) = owner {
                self.end_search(&owner);
            }
            return Ok(SearchPage::of_all(run_read!(self, browse_sync(query))?));
        }
        // Nobody can end the search of a caller without a name, so it ends with the answer.
        // What it has found out is remembered for the next question.
        let owner = owner.and_then(|owner| {
            let turn = self.searches().arrived(&owner, &query)?;
            Some((owner, turn))
        });
        let keep = |search| {
            if let Some((owner, turn)) = &owner {
                self.searches().keep(owner, *turn, search);
            }
        };
        let wanted = query.offset.saturating_add(query.limit);
        self.search_results(query.clone(), PATIENCE, keep, wanted)
            .await
    }
    fn search_owners(&self) -> Vec<String> {
        self.searches().last.keys().cloned().collect()
    }
    fn end_search(&self, owner: &str) {
        self.searches().last.remove(owner);
    }
    async fn details(&self, opaque_id: &str, max_text_bytes: usize) -> BackendResult<EntryDetails> {
        let id = opaque_id.to_owned();
        run_read!(self, details_sync(&id, max_text_bytes))
    }
    async fn revision(&self, opaque_id: &str) -> BackendResult<u64> {
        let id = opaque_id.to_owned();
        run_read!(self, revision_sync(&id))
    }
    async fn thumbnail(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        edge: u32,
    ) -> BackendResult<EntryThumbnail> {
        let id = opaque_id.to_owned();
        run_backend!(self, thumbnail_sync(&id, expected_revision, edge))
    }
    async fn capture_screenshot(
        &self,
        region: ScreenshotRegion,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        // Hold the launch gate through publication so wipe cannot overtake a direct capture.
        let _gate = self.operation_gate.lock().await;
        self.ensure_running()?;
        self.capture_region(region, max_bytes).await
    }
    async fn interactive_screenshot(
        &self,
        request: crate::backend::InteractiveScreenshot,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let _gate = self.operation_gate.lock().await;
        self.ensure_running()?;
        screenshot::launch(self, request, max_bytes)
    }
    async fn publish(
        &self,
        mime: &str,
        bytes: Secret<Content>,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let mime = mime.to_owned();
        run_backend!(self, publish_sync(&mime, bytes, max_bytes))
    }
    async fn publish_sensitive(
        &self,
        text: Secret<String>,
        seconds: u16,
    ) -> BackendResult<OperationResult> {
        run_backend!(self, publish_sensitive_sync(text, seconds))
    }
    async fn publish_files(
        &self,
        selection: FileSelection,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        run_backend!(self, publish_files_sync(selection, max_bytes))
    }
    async fn mutate(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        mutation: BackendMutation,
    ) -> BackendResult<OperationResult> {
        mutation.require_revision(expected_revision)?;
        let _gate = self.operation_gate.lock().await;
        if matches!(mutation, BackendMutation::Wipe | BackendMutation::Cleanup) {
            self.operations.stop().await?;
        }
        let id = opaque_id.to_owned();
        if let BackendMutation::Annotate { max_bytes } = mutation {
            let staged = run_backend!(self, stage_annotation(&id, expected_revision, max_bytes))?;
            return self.launch_annotation(staged);
        }
        run_backend!(self, mutate_sync(&id, expected_revision, mutation))
    }
    async fn remove_many(&self, targets: &[EntryTarget]) -> BackendResult<OperationResult> {
        let targets = targets.to_vec();
        run_backend!(self, remove_entries(&targets))
    }
    async fn replace(
        &self,
        opaque_id: &str,
        expected_revision: u64,
        mime: &str,
        value: Secret<String>,
    ) -> BackendResult<ReplacementResult> {
        let id = opaque_id.to_owned();
        let mime = mime.to_owned();
        run_backend!(
            self,
            replace_sync(
                &id,
                expected_revision,
                &mime,
                value.reveal_secret().as_bytes()
            )
        )
    }
    async fn cancel_operation(&self, operation_id: &str) -> BackendResult<bool> {
        self.operations.cancel(operation_id).await
    }
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> BackendResult<T> + Send + 'static,
) -> BackendResult<T> {
    spawn_blocking(work)
        .await
        .map_err(|_| operation_failed("Clipboard backend task failed"))?
}
/// The addresses of the files, a line for each.
fn encode_file_uris(paths: &[FilePath]) -> BackendResult<Secret<Content>> {
    // A text that grows leaves what it was behind, so there is room for all: three letters for
    // each byte.
    let bytes = |path: &FilePath| "file://\r\n".len() + 3 * path.reveal_secret().as_os_str().len();
    let mut lines = Vec::with_capacity(paths.iter().map(bytes).sum());
    for path in paths {
        let uri = Url::from_file_path(path.reveal_secret())
            .map_err(|()| invalid_data("File selection path is invalid"))?;
        let uri = Secret::new(String::from(uri));
        lines.extend_from_slice(uri.reveal_secret().as_bytes());
        lines.extend_from_slice(b"\r\n");
    }
    Ok(secret(lines))
}
/// `None` if somebody else has it until then.
fn lock_by(lock: &Mutex<()>, until: Instant) -> Option<MutexGuard<'_, ()>> {
    loop {
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(guard)) => return Some(guard.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() >= until => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}
fn lock_error() -> BackendError {
    operation_failed("Clipboard backend state is unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EntryAction;
    use crate::selection::plain;
    fn fixture() -> (tempfile::TempDir, HistoryBackend) {
        let directory = tempfile::tempdir().unwrap();
        let store = HistoryStore::open(&directory.path().join("history.db")).unwrap();
        let mut policy = store.policy().unwrap();
        policy.admission = true;
        store.apply_policy(policy).unwrap();
        (directory, HistoryBackend::from_store(store))
    }
    #[test]
    fn a_detached_backend_never_opens_the_user_store() {
        let backend = HistoryBackend::default();
        assert!(backend.storage.is_none());
        assert!(backend.store().is_err());
    }
    #[tokio::test]
    async fn edits_report_committed_content_when_publication_fails() {
        let (_directory, backend) = fixture();
        let store = backend.store().unwrap();
        let entry = store.insert("text/plain", b"before").unwrap();
        // This commits within storage policy but exceeds the publication limit;
        // no Wayland compositor or external process is needed to inject failure.
        let value = "x".repeat(MAX_DETAILS_BYTES + 1);
        let result = backend
            .replace(
                &entry.id,
                entry.revision,
                "text/plain",
                Secret::new(value.clone()),
            )
            .await
            .unwrap();
        assert!(!result.selection_published);
        assert!(result.publication_message.contains("committed"));
        // Whoever edits is told what that does not do.
        let left = clip_api::LEFT_AFTER_EDITING;
        assert!(result.publication_message.ends_with(left));
        assert_eq!(result.entry.entry.id, entry.id);
        assert!(result.entry.preview_truncated);
        assert_eq!(
            store.get(&entry.id, None).unwrap().bytes(),
            value.as_bytes()
        );
        assert!(
            backend
                .replace(
                    &entry.id,
                    entry.revision,
                    "text/plain",
                    Secret::new("stale".into())
                )
                .await
                .is_err()
        );
        backend.shutdown().await.unwrap();
        backend.shutdown().await.unwrap();
        assert!(
            backend
                .capture_screenshot(
                    ScreenshotRegion {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1
                    },
                    1024
                )
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn details_and_actions_do_not_require_prior_query_or_projection() {
        let (_directory, backend) = fixture();
        let entry = backend
            .store()
            .unwrap()
            .insert("text/plain", b"hello")
            .unwrap();
        assert_eq!(
            backend
                .details(&entry.id, 100)
                .await
                .unwrap()
                .text
                .unwrap()
                .reveal_secret(),
            "hello"
        );
        backend
            .mutate(
                &entry.id,
                Some(entry.revision),
                BackendMutation::SetFavorite(true),
            )
            .await
            .unwrap();
        assert!(
            backend
                .mutate(&entry.id, Some(entry.revision), BackendMutation::Remove)
                .await
                .is_err()
        );
        let revision = backend.revision(&entry.id).await.unwrap();
        backend
            .mutate(&entry.id, Some(revision), BackendMutation::Remove)
            .await
            .unwrap();
        assert!(backend.details(&entry.id, 100).await.is_err());
        backend.shutdown().await.unwrap();
    }
    #[derive(Default)]
    struct Recorder(std::sync::Mutex<Vec<(String, Vec<u8>)>>);
    impl crate::selection::SelectionPublisher for Recorder {
        fn publish(&self, mime: &str, bytes: Secret<Content>) -> BackendResult<()> {
            self.0
                .lock()
                .unwrap()
                .push((mime.to_owned(), plain(&bytes).to_vec()));
            Ok(())
        }
    }
    #[tokio::test]
    async fn entry_mutations_publish_reorder_and_report_through_the_store() {
        let (_directory, backend) = fixture();
        let recorder = Arc::new(Recorder::default());
        let backend = HistoryBackend {
            selection: SelectionService::with_publisher(recorder.clone()),
            ..backend
        };
        let store = backend.store().unwrap();
        let old = store.insert("text/plain", b"old").unwrap();
        let new = store.insert("text/plain", b"new").unwrap();
        let mutate = |id: &str, mutation| {
            let backend = backend.clone();
            let id = id.to_owned();
            async move {
                let revision = backend.revision(&id).await.unwrap();
                backend.mutate(&id, Some(revision), mutation).await
            }
        };
        // Copying an older entry publishes its bytes and makes it current and newest.
        let copied = mutate(&old.id, BackendMutation::Restore { max_bytes: 1024 }).await;
        assert_eq!(
            copied.unwrap().kind,
            OperationKind::Entry(EntryAction::Copy)
        );
        assert_eq!(
            *recorder.0.lock().unwrap(),
            [("text/plain".to_owned(), b"old".to_vec())]
        );
        let page = backend.query(HistoryQuery {
            query: String::new(),
            generation: 0,
            offset: 0,
            limit: 10,
            collapse_self_echoes: true,
        });
        let page = page.await.unwrap();
        assert_eq!(page.current.unwrap().id, old.id);
        assert_eq!(page.entries[0].id, old.id);
        for (favorite, action) in [
            (true, EntryAction::Favorite),
            (false, EntryAction::Unfavorite),
        ] {
            let result = mutate(&new.id, BackendMutation::SetFavorite(favorite)).await;
            assert_eq!(result.unwrap().kind, OperationKind::Entry(action));
            assert_eq!(store.get(&new.id, None).unwrap().summary.favorite, favorite);
        }
        let targets: Vec<_> = [&old, &new]
            .into_iter()
            .map(|entry| EntryTarget {
                opaque_id: entry.id.clone(),
                expected_revision: store.entry_revision(&entry.id).unwrap(),
            })
            .collect();
        let removed = backend.remove_many(&targets).await.unwrap();
        let expected = format!(
            "2 clipboard entries deleted. {}",
            clip_api::LEFT_AFTER_DELETING
        );
        assert_eq!(removed.message, expected);
        assert_eq!(
            store.revision().unwrap(),
            backend.change_token().await.unwrap()
        );
        assert!(backend.details(&old.id, 100).await.is_err());
        backend.shutdown().await.unwrap();
    }

    /// What needs no history works without one, and what needs it says why there is none.
    #[tokio::test]
    async fn a_damaged_history_is_no_reason_not_to_publish() {
        let damage = BackendError::damaged("made-up damage");
        let mut backend = HistoryBackend::without_history(&Config::default(), &damage);
        let recorder = Arc::new(Recorder::default());
        backend.selection = SelectionService::with_publisher(recorder.clone());
        let published = backend.publish("text/plain", secret(b"made-up"), 1024);
        assert_eq!(published.await.unwrap().kind, OperationKind::Publish);
        assert_eq!(recorder.0.lock().unwrap().len(), 1);
        for refused in [
            backend.change_token().await.map(drop),
            backend
                .mutate("", None, BackendMutation::Wipe)
                .await
                .map(drop),
        ] {
            let refused = refused.unwrap_err();
            assert_eq!(refused.kind, BackendErrorKind::Damaged);
            assert!(refused.to_string().contains("made-up damage"), "{refused}");
        }
        assert!(!backend.status().await.available);
        backend.shutdown().await.unwrap();
    }

    /// The generation is the caller's own number, and may begin again at any time.
    #[tokio::test]
    async fn the_last_search_of_a_caller_is_kept_and_no_other() {
        let (_directory, backend) = fixture();
        let store = backend.store().unwrap();
        store.insert("text/plain", b"orchard and meadow").unwrap();
        let ask = async |owner: Option<&str>, query: &str, generation| {
            let query = HistoryQuery {
                query: query.into(),
                generation,
                offset: 0,
                limit: 10,
                collapse_self_echoes: false,
            };
            let request = SearchRequest {
                owner: owner.map(str::to_owned),
                query,
            };
            // What is found in time comes first, and the rest to whoever asks again.
            let page = loop {
                let page = backend.search(request.clone()).await.unwrap();
                if page.complete {
                    break page;
                }
            };
            assert_eq!(page.entries.len(), 1);
        };
        let kept = |owner: &str| backend.searches().of(owner);
        for (query, generation) in [("orchard", 10), ("meadow", 1), ("and", 1), ("orchard", 0)] {
            ask(Some(":1.1"), query, generation).await;
            let expected = store.search(query, false).unwrap();
            assert!(kept(":1.1").is_some_and(|it| it.is(&expected)), "{query}");
        }
        // Whoever cannot be told from others does not take their search away.
        ask(None, "meadow", 11).await;
        assert_eq!(backend.search_owners(), [":1.1"]);
        assert!(kept(":1.1").is_some());
        assert_eq!(backend.searches().last.len(), 1);
        // What was asked before the caller left is not kept after that.
        let query = HistoryQuery {
            query: "meadow".into(),
            generation: 0,
            offset: 0,
            limit: 10,
            collapse_self_echoes: false,
        };
        let turn = backend.searches().arrived(":1.1", &query).unwrap();
        backend.end_search(":1.1");
        let late = store.search("meadow", false).unwrap();
        backend.searches().keep(":1.1", turn, late);
        assert!(kept(":1.1").is_none());
        backend.shutdown().await.unwrap();
    }
}
