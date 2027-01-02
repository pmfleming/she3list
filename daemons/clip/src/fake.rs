use std::{
    collections::HashSet,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use shelllist_daemon_core::socket::Secret;
use tokio::sync::broadcast;

#[cfg(test)]
use crate::model::{EntryKind, EntrySummary};
use crate::{
    backend::{
        BackendError, BackendMutation, BackendResult, ClipboardBackend, Content, EntryTarget,
        FileSelection, HistoryQuery, ScreenshotRegion,
    },
    classification::{bounded_preview, classify},
    model::{
        BackendStatus, EntryAction, EntryDetails, EntryThumbnail, HistoryPage, OperationKind,
        OperationResult, ReplacementResult, acted, completed, paginate,
    },
};

#[derive(Clone)]
pub struct FakeBackend {
    entries: Arc<RwLock<Vec<EntryDetails>>>,
    operation_events: broadcast::Sender<OperationResult>,
    #[cfg(test)]
    pub(crate) hooks: TestHooks,
}

/// Test-only fault injection and pause points.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct TestHooks {
    fail_publication: bool,
    pub details_gate: Option<Arc<DetailsGate>>,
    /// Something is written before every look at the revision; counts the looks.
    pub restless: Option<Arc<std::sync::atomic::AtomicU64>>,
    pub query_gate: Option<Arc<DetailsGate>>,
    pub operation_gate: Option<Arc<DetailsGate>>,
    pub replace_gate: Option<Arc<DetailsGate>>,
    pub cancel_gate: Option<Arc<DetailsGate>>,
    operations: Option<Arc<TestOperations>>,
}

#[cfg(test)]
struct TestOperations {
    backend: crate::history::HistoryBackend,
    finishes: std::sync::Mutex<std::collections::VecDeque<tokio::sync::oneshot::Receiver<bool>>>,
}

/// Announces each arrival, then holds it until a permit is released.
#[cfg(test)]
pub(crate) struct DetailsGate {
    pub entered: tokio::sync::Notify,
    pub release: tokio::sync::Semaphore,
}

#[cfg(test)]
impl DetailsGate {
    pub(crate) fn new(permits: usize) -> Arc<Self> {
        Arc::new(Self {
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Semaphore::new(permits),
        })
    }

    async fn pass(gate: Option<&Arc<Self>>) {
        if let Some(gate) = gate {
            gate.entered.notify_one();
            if let Ok(permit) = gate.release.acquire().await {
                permit.forget();
            }
        }
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
            operation_events: broadcast::channel(16).0,
            #[cfg(test)]
            hooks: TestHooks::default(),
        }
    }
}

impl FakeBackend {
    pub fn with_entries(entries: Vec<EntryDetails>) -> Self {
        Self {
            entries: Arc::new(RwLock::new(entries)),
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn with_operations(
        mut self,
        finishes: Vec<tokio::sync::oneshot::Receiver<bool>>,
    ) -> Self {
        self.hooks.operations = Some(Arc::new(TestOperations {
            backend: Default::default(),
            finishes: std::sync::Mutex::new(finishes.into()),
        }));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_failed_publication(mut self) -> Self {
        self.hooks.fail_publication = true;
        self
    }

    fn entries(&self) -> BackendResult<std::sync::RwLockReadGuard<'_, Vec<EntryDetails>>> {
        self.entries.read().map_err(fake_unavailable)
    }

    fn mutate_entry<T>(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        mutate: impl FnOnce(&mut EntryDetails) -> T,
    ) -> BackendResult<T> {
        let mut entries = self.entries.write().map_err(fake_unavailable)?;
        let entry = entries
            .iter_mut()
            .find(|item| item.entry.id == opaque_id)
            .ok_or_else(unknown_entry)?;
        check_revision(expected_revision, entry.entry.revision)?;
        Ok(mutate(entry))
    }

    fn with_entry<T>(
        &self,
        opaque_id: &str,
        read: impl FnOnce(&EntryDetails) -> T,
    ) -> BackendResult<T> {
        self.entries()?
            .iter()
            .find(|item| item.entry.id == opaque_id)
            .map(read)
            .ok_or_else(unknown_entry)
    }

    fn validate_revision(&self, opaque_id: &str, expected: Option<u64>) -> BackendResult<()> {
        let actual = self.with_entry(opaque_id, |item| item.entry.revision)?;
        check_revision(expected, actual)
    }

    fn remove(&self, opaque_id: &str) -> BackendResult<OperationResult> {
        let mut entries = self.entries.write().map_err(fake_unavailable)?;
        let position = entries
            .iter()
            .position(|item| item.entry.id == opaque_id)
            .ok_or_else(unknown_entry)?;
        entries.remove(position);
        Ok(acted(EntryAction::Delete, "Fake entry deleted"))
    }

    fn wipe(&self) -> BackendResult<OperationResult> {
        self.entries.write().map_err(fake_unavailable)?.clear();
        Ok(completed(OperationKind::Wipe, "Fake history cleared"))
    }

    fn favorite(&self, opaque_id: &str, favorite: bool) -> BackendResult<OperationResult> {
        self.mutate_entry(opaque_id, None, |entry| entry.entry.favorite = favorite)?;
        let action = if favorite {
            EntryAction::Favorite
        } else {
            EntryAction::Unfavorite
        };
        Ok(acted(action, "Fake favorite updated"))
    }
}

#[async_trait]
impl ClipboardBackend for FakeBackend {
    fn operation_events(&self) -> broadcast::Receiver<OperationResult> {
        #[cfg(test)]
        if let Some(operations) = &self.hooks.operations {
            return operations.backend.operation_events();
        }
        self.operation_events.subscribe()
    }

    #[cfg(test)]
    fn operation_status(&self, id: &str) -> BackendResult<Option<OperationResult>> {
        match &self.hooks.operations {
            Some(operations) => operations.backend.operation_status(id),
            None => Ok(None),
        }
    }

    #[cfg(test)]
    fn active_operations(&self) -> BackendResult<HashSet<String>> {
        match &self.hooks.operations {
            Some(operations) => operations.backend.active_operations(),
            None => Ok(Default::default()),
        }
    }

    #[cfg(test)]
    async fn interactive_screenshot(
        &self,
        _: crate::backend::InteractiveScreenshot,
        _: u64,
    ) -> BackendResult<OperationResult> {
        DetailsGate::pass(self.hooks.operation_gate.as_ref()).await;
        let operations = self
            .hooks
            .operations
            .as_ref()
            .ok_or_else(|| BackendError::unavailable("No test operation fixture"))?;
        let finish = operations
            .finishes
            .lock()
            .map_err(fake_unavailable)?
            .pop_front()
            .ok_or_else(|| BackendError::unavailable("No test operation queued"))?;
        operations.backend.test_operation(finish)
    }

    async fn status(&self) -> BackendStatus {
        BackendStatus {
            available: true,
            engine: "fake".into(),
            detail: "test-backend".into(),
        }
    }

    async fn change_token(&self) -> BackendResult<u64> {
        #[cfg(test)]
        if let Some(looks) = &self.hooks.restless {
            let looks = looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            assert!(looks < 1000, "nobody gives up");
            return Ok(u64::MAX - 1000 + looks);
        }
        Ok(self.entries()?.iter().map(|item| item.entry.revision).sum())
    }

    async fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        #[cfg(test)]
        DetailsGate::pass(self.hooks.query_gate.as_ref()).await;
        let needle = query.query.trim().to_lowercase();
        let entries = self.entries()?;
        let current = entries
            .iter()
            .find(|item| item.entry.current)
            .map(|item| item.entry.clone());
        let matches = entries
            .iter()
            .filter(|item| item.entry.favorite)
            .chain(entries.iter().filter(|item| !item.entry.favorite))
            .map(|item| &item.entry)
            .filter(|item| needle.is_empty() || item.preview.to_lowercase().contains(&needle));
        let (page, matched) = paginate(matches, query.offset, query.limit);
        let consumed = query.offset.saturating_add(page.len());
        let has_more = matched > consumed;
        Ok(HistoryPage {
            total: matched,
            // Same snapshot token as change_token, as the SQL store reports it.
            revision: entries.iter().map(|item| item.entry.revision).sum(),
            generation: query.generation,
            current,
            entries: page.into_iter().cloned().collect(),
            has_more,
            next_offset: has_more.then_some(consumed),
        })
    }

    async fn details(
        &self,
        opaque_id: &str,
        _max_text_bytes: usize,
    ) -> BackendResult<EntryDetails> {
        #[cfg(test)]
        DetailsGate::pass(self.hooks.details_gate.as_ref()).await;
        self.with_entry(opaque_id, told)
    }

    async fn revision(&self, opaque_id: &str) -> BackendResult<u64> {
        self.with_entry(opaque_id, |item| item.entry.revision)
    }

    async fn thumbnail(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        _edge: u32,
    ) -> BackendResult<EntryThumbnail> {
        self.validate_revision(opaque_id, expected_revision)?;
        Err(BackendError::not_found(format!(
            "No thumbnail fixture for {}",
            opaque_id
        )))
    }

    async fn capture_screenshot(
        &self,
        _region: ScreenshotRegion,
        _max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        Ok(completed(
            OperationKind::Screenshot,
            "Fake screenshot copied",
        ))
    }

    async fn publish(
        &self,
        mime: &str,
        bytes: Secret<Content>,
        _max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        if mime.is_empty() || bytes.reveal_secret().as_ref().is_empty() {
            return Err(BackendError::new(
                crate::backend::BackendErrorKind::InvalidData,
                "Published clipboard content must have a MIME type and non-empty bytes",
            ));
        }
        Ok(completed(
            OperationKind::Publish,
            "Fake clipboard content published",
        ))
    }

    async fn publish_files(
        &self,
        _: FileSelection,
        _max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        Ok(completed(
            OperationKind::PublishFiles,
            "Fake file selection published",
        ))
    }

    async fn mutate(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        mutation: BackendMutation,
    ) -> BackendResult<OperationResult> {
        if mutation.require_revision(expected_revision)? {
            self.validate_revision(opaque_id, expected_revision)?;
        }
        #[cfg(test)]
        if self.hooks.fail_publication
            && matches!(
                mutation,
                BackendMutation::Restore { .. } | BackendMutation::ImageAsFile { .. }
            )
        {
            return Err(BackendError::new(
                crate::backend::BackendErrorKind::OperationFailed,
                "Injected publication failure",
            ));
        }
        match mutation {
            BackendMutation::Restore { .. } => {
                Ok(acted(EntryAction::Copy, "Fake operation completed"))
            }
            BackendMutation::ImageAsFile { .. } => {
                Ok(acted(EntryAction::ImageAsFile, "Fake operation completed"))
            }
            BackendMutation::Annotate { .. } => {
                Ok(acted(EntryAction::Annotate, "Fake operation completed"))
            }
            BackendMutation::Remove => self.remove(opaque_id),
            BackendMutation::SetFavorite(value) => self.favorite(opaque_id, value),
            BackendMutation::Wipe => self.wipe(),
            BackendMutation::Cleanup => Ok(acted(EntryAction::Cleanup, "Fake caches cleared")),
        }
    }

    async fn remove_many(&self, targets: &[EntryTarget]) -> BackendResult<OperationResult> {
        let mut entries = self.entries.write().map_err(fake_unavailable)?;
        for target in targets {
            let entry = entries
                .iter()
                .find(|item| item.entry.id == target.opaque_id)
                .ok_or_else(unknown_entry)?;
            check_revision(Some(target.expected_revision), entry.entry.revision)?;
        }
        let ids = targets
            .iter()
            .map(|target| target.opaque_id.as_str())
            .collect::<HashSet<_>>();
        entries.retain(|entry| !ids.contains(entry.entry.id.as_str()));
        let count = targets.len();
        Ok(completed(
            OperationKind::DeleteMany,
            &format!("{count} fake clipboard entries deleted"),
        ))
    }

    async fn replace(
        &self,
        opaque_id: &str,
        expected_revision: u64,
        mime: &str,
        value: Secret<String>,
    ) -> BackendResult<ReplacementResult> {
        #[cfg(test)]
        DetailsGate::pass(self.hooks.replace_gate.as_ref()).await;
        let bytes = value.reveal_secret().as_bytes();
        let entry = self.mutate_entry(opaque_id, Some(expected_revision), |details| {
            details.entry.revision = details.entry.revision.saturating_add(1);
            details.entry.kind = classify(mime, bytes);
            details.entry.mime = mime.into();
            details.entry.byte_size = bytes.len() as u64;
            details.entry.preview = bounded_preview(bytes, bytes.len());
            details.text = Some(Secret::new(value.reveal_secret().clone()));
            told(details)
        })?;
        #[cfg(test)]
        if self.hooks.fail_publication {
            return Ok(ReplacementResult {
                entry,
                selection_published: false,
                publication_message: "Replacement committed, but publication failed".into(),
            });
        }
        Ok(ReplacementResult {
            entry,
            selection_published: true,
            publication_message: "Replacement published to the clipboard".into(),
        })
    }

    async fn cancel_operation(&self, _operation_id: &str) -> BackendResult<bool> {
        #[cfg(test)]
        DetailsGate::pass(self.hooks.cancel_gate.as_ref()).await;
        #[cfg(test)]
        if let Some(operations) = &self.hooks.operations {
            return operations.backend.cancel_operation(_operation_id).await;
        }
        Ok(false)
    }
}

/// An answer with the entry. A secret has no clone.
fn told(details: &EntryDetails) -> EntryDetails {
    let text = details.text.as_ref();
    EntryDetails {
        entry: details.entry.clone(),
        text: text.map(|it| Secret::new(it.reveal_secret().clone())),
        files: vec![],
        files_left_out: 0,
        image: details.image,
        preview_truncated: details.preview_truncated,
    }
}

fn check_revision(expected: Option<u64>, actual: u64) -> BackendResult<()> {
    if expected.is_some_and(|revision| revision != actual) {
        return Err(BackendError::stale("Clipboard entry revision is stale"));
    }
    Ok(())
}

fn fake_unavailable<T>(_: std::sync::PoisonError<T>) -> BackendError {
    BackendError::unavailable("Fake clipboard backend is unavailable")
}

fn unknown_entry() -> BackendError {
    BackendError::not_found("Unknown clipboard entry ID")
}

/// A text that is its own name.
#[cfg(test)]
pub(crate) fn text_entry(text: &str) -> EntryDetails {
    EntryDetails {
        entry: EntrySummary {
            id: text.into(),
            revision: 1,
            kind: EntryKind::Text,
            mime: "text/plain".into(),
            byte_size: text.len() as u64,
            favorite: false,
            current: false,
            preview: text.into(),
        },
        text: Some(Secret::new(text.into())),
        files: vec![],
        files_left_out: 0,
        image: None,
        preview_truncated: false,
    }
}

/// Wait until `id` is no longer an active operation of `backend`.
#[cfg(test)]
pub(crate) async fn until_inactive(backend: &dyn ClipboardBackend, id: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while backend.active_operations().unwrap().contains(id) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
