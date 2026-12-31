//! What the daemon answers: the body of a reply, or why it refused.
use std::borrow::Cow;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shelllist_daemon_core::ApiError;

use crate::{
    API,
    model::{EntryDetails, EntrySummary, EntryThumbnail, Operation, Seal},
};

/// The body of every reply. The variants with a name have one field; the others say more
/// beside it, and their type is the whole body.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Session { session: Session },
    History(HistoryReply),
    Search(SearchReply),
    Revision(RevisionReply),
    Entry { entry: EntryDetails },
    Thumbnail { thumbnail: EntryThumbnail },
    Operation { operation: Operation },
    Edit { edit: Edit },
    EditCancelled { edit: EditCancelled },
    Committed(CommitReply),
    Paused(PauseReply),
    Settings(SettingsReply),
    SettingsUpdated { settings: UpdatedSettings },
    Challenge { challenge: Challenge },
    Subscribed(Subscribed),
    Cancelled(Cancelled),
}

/// A window that asked for the clipboard, and where to paste when it is hidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Session {
    pub id: String,
    pub target_available: bool,
    /// `copy-paste` when there is a target, `copy-only` when not.
    pub paste_mode: Cow<'static, str>,
    pub expires_in_ms: u64,
    /// `active`, `hidden`, `finished` or `ended`.
    pub state: Cow<'static, str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryReply {
    pub history: History,
    #[serde(rename = "_history")]
    pub seal: Seal,
}

/// A page. At most 200 entries, and none of them has its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct History {
    /// All that match, not only this page.
    pub total: usize,
    pub revision: u64,
    /// `revision` as text, for readers whose numbers are floats.
    pub snapshot_revision: String,
    pub generation: u64,
    pub current: Option<EntrySummary>,
    pub entries: Vec<EntrySummary>,
    pub has_more: bool,
    #[serde(flatten)]
    pub next: Next,
}

/// Where the next page begins, in the way the page was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Next {
    Cursor {
        next_cursor: Option<String>,
        offset: usize,
        search_limited: bool,
    },
    Offset {
        next_offset: Option<usize>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchReply {
    pub search: Search,
    #[serde(rename = "_history")]
    pub seal: Seal,
}

/// A page of a search that may still run. It comes as soon as the page is full, or the
/// search is over, or after a moment with what is there. What a search has found keeps its
/// place while the history stays the same: only further entries come after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Search {
    pub generation: u64,
    pub revision: u64,
    /// `revision` as text. Give it back with the request for the next page.
    pub snapshot_revision: String,
    pub offset: usize,
    /// At most 200, and none of them has its content.
    pub entries: Vec<EntrySummary>,
    pub current: Option<EntrySummary>,
    /// All that match so far, not only this page.
    pub found: usize,
    /// How many entries were searched, and how many there are.
    pub searched: usize,
    pub entries_total: usize,
    /// Nothing more will be found: `found` is the total.
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RevisionReply {
    pub revision: u64,
    pub snapshot_revision: String,
    #[serde(rename = "_history")]
    pub seal: Seal,
}

/// Text to edit, whole: larger entries cannot be edited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Edit {
    pub id: String,
    pub entry_id: String,
    pub revision: u64,
    pub mime: String,
    pub value: String,
    pub max_bytes: usize,
    pub expires_in_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditCancelled {
    pub id: String,
    pub cancelled: bool,
}

/// The entry is saved. Whether it was also copied is another matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitReply {
    pub entry: EntryDetails,
    pub publication: Publication,
    /// Only when the commit named a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<Paste>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Publication {
    pub published: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Paste {
    pub session_id: String,
    pub prepared: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PauseReply {
    pub capture: Capture,
    pub settings: ClipboardSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capture {
    pub paused: bool,
    pub private_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsReply {
    pub settings: ClipboardSettings,
    pub capture: CaptureState,
    pub retention: RetentionState,
    /// Why the saved settings were not used, if they were not, and which limits hold then.
    pub load_error: Option<String>,
}

/// The settings, which the daemon also keeps as a file. Unless capture is verified,
/// `capture_paused` and `private_mode` are false here: they never promise privacy that
/// was not checked. [`CaptureState`] has what is wanted and what is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ClipboardSettings {
    pub max_entries: u32,
    pub max_favorites: u32,
    pub max_entry_bytes: u64,
    pub capture_paused: bool,
    pub private_mode: bool,
    pub collapse_self_echoes: bool,
}

/// The settings as they are after a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdatedSettings {
    #[serde(flatten)]
    pub settings: ClipboardSettings,
    /// How many entries the new limits removed, and what that does not do. Only if there
    /// were any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            max_entries: 1000,
            max_favorites: 100,
            max_entry_bytes: 16 * 1024 * 1024,
            capture_paused: true,
            private_mode: false,
            collapse_self_echoes: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureState {
    pub desired_paused: bool,
    pub desired_private_mode: bool,
    pub paused: Option<bool>,
    pub private_mode: bool,
    pub verified: bool,
    pub error: Option<String>,
    /// A capture dropped after a definite storage failure while capture kept
    /// running; cleared by the next stored capture.
    pub last_dropped: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RetentionState {
    pub desired_max_entries: u32,
    pub desired_max_favorites: u32,
    pub desired_max_entry_bytes: u64,
    pub desired_max_total_bytes: u64,
    pub effective: Option<RetentionLimits>,
    pub synchronized: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RetentionLimits {
    pub max_entries: u32,
    pub max_favorites: u32,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

/// Send `confirmation` back with `id` to wipe the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Challenge {
    pub id: String,
    pub confirmation: Cow<'static, str>,
    pub expires_in_ms: u64,
}

/// The answer to a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
    pub streams: Vec<String>,
}

/// The answer to a cancelled subscription or operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancelled {
    pub cancelled: String,
    pub kind: RequestKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    Subscription,
    Operation,
}

/// Why the daemon refused. The framework around it adds codes of its own:
/// `request-too-large`, `rejected-before-dispatch` and `owner-required`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    ValidationError,
    UnsupportedMethod,
    UnsupportedStream,
    SubscriptionUnavailable,
    RequestNotFound,
    /// The caller has gone.
    OwnerUnavailable,
    /// It may have happened. Do not do it again by itself.
    OutcomeUnknown,
    BackendUnavailable,
    EntryNotFound,
    StaleAction,
    InvalidEntry,
    OperationFailed,
    EditError,
    StaleTarget,
    StaleEntry,
    StaleCursor,
    /// Too much is going on at once, and nothing was begun. Ask again in a moment.
    Busy,
    /// The caller asked for another text meanwhile, so nobody waits for this answer.
    Superseded,
    SearchFailed,
    /// There is no history to ask, and the message says why. If it is damaged, nothing is
    /// recorded, and it stays as it is until the person has decided about it.
    HistoryUnavailable,
    OperationUnknown,
    SettingsError,
}

impl ErrorCode {
    pub const ALL: &[Self] = &[
        Self::ValidationError,
        Self::UnsupportedMethod,
        Self::UnsupportedStream,
        Self::SubscriptionUnavailable,
        Self::RequestNotFound,
        Self::OwnerUnavailable,
        Self::OutcomeUnknown,
        Self::BackendUnavailable,
        Self::EntryNotFound,
        Self::StaleAction,
        Self::InvalidEntry,
        Self::OperationFailed,
        Self::EditError,
        Self::StaleTarget,
        Self::StaleEntry,
        Self::StaleCursor,
        Self::Busy,
        Self::Superseded,
        Self::SearchFailed,
        Self::HistoryUnavailable,
        Self::OperationUnknown,
        Self::SettingsError,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ValidationError => "validation-error",
            Self::UnsupportedMethod => "unsupported-method",
            Self::UnsupportedStream => "unsupported-stream",
            Self::SubscriptionUnavailable => "subscription-unavailable",
            Self::RequestNotFound => "request-not-found",
            Self::OwnerUnavailable => "owner-unavailable",
            Self::OutcomeUnknown => "outcome-unknown",
            Self::BackendUnavailable => "backend-unavailable",
            Self::EntryNotFound => "entry-not-found",
            Self::StaleAction => "stale-action",
            Self::InvalidEntry => "invalid-entry",
            Self::OperationFailed => "operation-failed",
            Self::EditError => "edit-error",
            Self::StaleTarget => "stale-target",
            Self::StaleEntry => "stale-entry",
            Self::StaleCursor => "stale-cursor",
            Self::Busy => "busy",
            Self::Superseded => "superseded",
            Self::SearchFailed => "search-failed",
            Self::HistoryUnavailable => "history-unavailable",
            Self::OperationUnknown => "operation-unknown",
            Self::SettingsError => "settings-error",
        }
    }

    /// The same request may work later, or once the entry has been read again.
    pub const fn retryable(self) -> bool {
        matches!(self, Self::BackendUnavailable | Self::StaleEntry)
    }

    /// `None` for a code of the framework, or of a newer daemon.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == code)
    }
}

/// A reply as it is sent, with sorted keys.
pub fn success(reply: Reply) -> Value {
    shelllist_daemon_core::success(
        API,
        serde_json::to_value(reply).expect("serializable clip-api reply"),
    )
}

/// A refusal as it is sent.
pub fn error(code: ErrorCode, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(
        API,
        ApiError::new(code.as_str(), message).with_retryable(code.retryable()),
    )
}
