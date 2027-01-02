use std::{error::Error, fmt};

use async_trait::async_trait;
use shelllist_daemon_core::socket::Secret;
use tokio::sync::broadcast;

use crate::model::{
    BackendStatus, EntryAction, EntryDetails, EntryThumbnail, HistoryPage, OperationResult,
    ReplacementResult, SearchPage, SearchRequest,
};

pub const MAX_WAYLAND_SELECTION_BYTES: u64 = clip_api::MAX_CONTENT_BYTES as u64;

pub use crate::model::HistoryQuery;
pub use clip_api::{
    MAX_FILES, MAX_QUERY_BYTES, MAX_QUERY_LIMIT,
    params::{
        Content, EntryTarget, FileSelection, FileSelectionOperation, InteractiveScreenshot,
        ScreenshotMode, ScreenshotRegion,
    },
};

pub(crate) fn valid_dimensions(width: u32, height: u32) -> bool {
    (1..=16_384).contains(&width)
        && (1..=16_384).contains(&height)
        && u64::from(width) * u64::from(height) <= 32 * 1024 * 1024
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendErrorKind {
    /// The history cannot be read or written now.
    Unavailable,
    NotFound,
    Stale,
    InvalidData,
    OperationFailed,
    Busy,
    /// The daemon is going away, and nothing was done.
    Stopping,
    TooLarge {
        most: u64,
    },
    /// An entry names a file that is not there any more.
    FileGone,
    /// Another interactive screenshot is under way.
    OneRuns,
    /// Entries are deleted, but a copy of a content is left.
    CopyLeft,
    /// Whether to record could not be stored.
    NotStored,
    /// What was asked is stored, but recording does not follow it.
    NotFollowed,
    /// What is stored is no history, or not a whole one. Nothing was done to it.
    Damaged,
}

#[derive(Debug, Clone)]
pub struct BackendError {
    pub kind: BackendErrorKind,
    message: String,
    uncertain: bool,
}

impl BackendError {
    pub fn new(kind: BackendErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            uncertain: false,
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Unavailable, message)
    }

    /// The write may or may not have committed, or storage is fenced after
    /// such a write. Only a restart's storage recovery can settle it.
    pub fn uncertain(message: impl Into<String>) -> Self {
        Self {
            uncertain: true,
            ..Self::unavailable(message)
        }
    }

    /// The same kind of error, and what follows from it.
    pub fn and(mut self, more: &str) -> Self {
        self.message += more;
        self
    }

    /// The same kind of error, when this was done already.
    pub fn after(mut self, done: &str) -> Self {
        self.message = format!("{done}, but {}", self.message);
        self
    }

    /// Every other error is a definite outcome: the write did not commit.
    pub const fn is_uncertain(&self) -> bool {
        self.uncertain
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::NotFound, message)
    }

    pub fn damaged(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Damaged, message)
    }

    pub fn stopping(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Stopping, message)
    }

    /// The same error, sorted otherwise by whoever knows what was done before it. What nobody
    /// knows stays so.
    pub fn of_kind(self, kind: BackendErrorKind) -> Self {
        Self { kind, ..self }
    }

    pub fn stale(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Stale, message)
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for BackendError {}

pub type BackendResult<T> = Result<T, BackendError>;

pub(crate) fn invalid_data(message: &'static str) -> BackendError {
    BackendError::new(BackendErrorKind::InvalidData, message)
}

pub(crate) fn operation_error(error: impl fmt::Display) -> BackendError {
    BackendError::new(BackendErrorKind::OperationFailed, error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendMutation {
    Restore { max_bytes: u64 },
    ImageAsFile { max_bytes: u64 },
    Annotate { max_bytes: u64 },
    Remove,
    SetFavorite(bool),
    Wipe,
    Cleanup,
}

impl BackendMutation {
    /// None for what needs nothing of the history but the entry.
    pub const fn for_action(action: EntryAction, max_bytes: u64) -> Option<Self> {
        match action {
            EntryAction::Copy | EntryAction::Paste => Some(Self::Restore { max_bytes }),
            EntryAction::ImageAsFile => Some(Self::ImageAsFile { max_bytes }),
            EntryAction::Annotate => Some(Self::Annotate { max_bytes }),
            EntryAction::Delete => Some(Self::Remove),
            EntryAction::Favorite => Some(Self::SetFavorite(true)),
            EntryAction::Unfavorite => Some(Self::SetFavorite(false)),
            EntryAction::Cleanup => Some(Self::Cleanup),
            EntryAction::OpenUrl | EntryAction::OpenFile | EntryAction::RevealFile => None,
        }
    }

    pub fn require_revision(self, revision: Option<u64>) -> BackendResult<bool> {
        let targets_entry = !matches!(self, Self::Wipe | Self::Cleanup);
        if targets_entry && revision.is_none() {
            return Err(BackendError::stale(
                "An expected clipboard entry revision is required",
            ));
        }
        Ok(targets_entry)
    }
}

#[async_trait]
pub trait ClipboardBackend: Send + Sync {
    fn operation_events(&self) -> broadcast::Receiver<OperationResult>;
    /// Authoritative snapshot, independent of broadcast delivery. Backends that
    /// launch asynchronous operations must include both editing and committing jobs.
    fn active_operations(&self) -> BackendResult<std::collections::HashSet<String>> {
        Ok(Default::default())
    }
    /// Current asynchronous operation or a bounded retained terminal result.
    /// Absence is unknown/expired, never proof of success or permission to replay.
    fn operation_status(&self, _id: &str) -> BackendResult<Option<OperationResult>> {
        Ok(None)
    }
    async fn status(&self) -> BackendStatus;
    /// Wakes after storage writes so observers need not poll `change_token`.
    /// `None` means the backend cannot signal changes and must be polled.
    fn history_changes(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        None
    }
    async fn change_token(&self) -> BackendResult<u64>;
    /// A page, and how many there are in all. With a text to search for, this takes as long
    /// as the whole search; dropping the future stops it.
    async fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage>;
    /// A page of what a search has found by now. The first call starts the search, which goes
    /// on in the background; every call waits a moment for its page to be full. Unless the
    /// backend searches in the background, the first answer is the whole one.
    async fn search(&self, request: SearchRequest) -> BackendResult<SearchPage> {
        self.query(request.query).await.map(SearchPage::of_all)
    }
    /// Callers whose search may still run.
    fn search_owners(&self) -> Vec<String> {
        Vec::new()
    }
    /// The caller is gone, and nobody wants its search any more.
    fn end_search(&self, _owner: &str) {}
    async fn revision(&self, opaque_id: &str) -> BackendResult<u64>;
    async fn details(&self, opaque_id: &str, max_text_bytes: usize) -> BackendResult<EntryDetails>;
    async fn thumbnail(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        edge: u32,
    ) -> BackendResult<EntryThumbnail>;
    async fn capture_screenshot(
        &self,
        region: ScreenshotRegion,
        max_bytes: u64,
    ) -> BackendResult<OperationResult>;
    async fn interactive_screenshot(
        &self,
        _request: InteractiveScreenshot,
        _max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        Err(BackendError::unavailable(
            "Interactive screenshots are unavailable",
        ))
    }
    async fn publish(
        &self,
        mime: &str,
        bytes: Secret<Content>,
        max_bytes: u64,
    ) -> BackendResult<OperationResult>;
    async fn publish_sensitive(
        &self,
        _text: Secret<String>,
        _seconds: u16,
    ) -> BackendResult<OperationResult> {
        Err(BackendError::unavailable(
            "Sensitive clipboard publication unavailable",
        ))
    }
    async fn publish_files(
        &self,
        selection: FileSelection,
        max_bytes: u64,
    ) -> BackendResult<OperationResult>;
    async fn mutate(
        &self,
        opaque_id: &str,
        expected_revision: Option<u64>,
        mutation: BackendMutation,
    ) -> BackendResult<OperationResult>;
    async fn remove_many(&self, targets: &[EntryTarget]) -> BackendResult<OperationResult>;
    async fn replace(
        &self,
        opaque_id: &str,
        expected_revision: u64,
        mime: &str,
        value: Secret<String>,
    ) -> BackendResult<ReplacementResult>;
    async fn cancel_operation(&self, operation_id: &str) -> BackendResult<bool>;
}
