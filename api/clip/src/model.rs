//! What the clipboard history consists of, and what the methods give.
use std::fmt;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Secret;

use crate::{
    Hidden,
    params::{EntryAction, FileSelectionOperation, Page},
    refusals::NoHistory,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    Text,
    Link,
    Image,
    Files,
    Html,
    Json,
    Color,
    Binary,
}

impl EntryKind {
    pub const ALL: [Self; 8] = [
        Self::Text,
        Self::Link,
        Self::Image,
        Self::Files,
        Self::Html,
        Self::Json,
        Self::Color,
        Self::Binary,
    ];
}

/// An entry without its content. `preview` is one line of at most 256 bytes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntrySummary {
    pub id: String,
    pub revision: u64,
    pub kind: EntryKind,
    pub mime: String,
    pub byte_size: u64,
    pub favorite: bool,
    pub current: bool,
    pub preview: String,
}

impl fmt::Debug for EntrySummary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EntrySummary")
            .field("id", &self.id)
            .field("revision", &self.revision)
            .field("kind", &self.kind)
            .field("mime", &self.mime)
            .field("byte_size", &self.byte_size)
            .field("favorite", &self.favorite)
            .field("current", &self.current)
            .field("preview", &Hidden(&self.preview))
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageMetadata {
    pub width: u32,
    pub height: u32,
}

/// A file that an entry names. Its name and address are content too.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePreview {
    pub display_name: String,
    pub uri: String,
    pub exists: bool,
    pub operation: FileSelectionOperation,
}

impl fmt::Debug for FilePreview {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FilePreview")
            .field("display_name", &Hidden(&self.display_name))
            .field("uri", &Hidden(&self.uri))
            .field("exists", &self.exists)
            .field("operation", &self.operation)
            .finish()
    }
}

/// `text` is at most 256 KiB, the start of the entry when `preview_truncated`. The rest
/// of a larger entry, and the bytes of an image, are never sent. `files` are the first 100 that
/// the text names, and less than [`MOST_FILES_BYTES`](crate::MOST_FILES_BYTES).
#[derive(Debug, Serialize, Deserialize)]
pub struct EntryDetails {
    pub entry: EntrySummary,
    pub text: Option<Secret<String>>,
    pub files: Vec<FilePreview>,
    pub image: Option<ImageMetadata>,
    pub preview_truncated: bool,
}

/// The picture is a PNG file at `path`, not in the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryThumbnail {
    pub entry_id: String,
    pub revision: u64,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// What an operation does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationKind {
    Entry(EntryAction),
    DeleteMany,
    Wipe,
    Publish,
    PublishSensitive,
    PublishFiles,
    Screenshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationStatus {
    /// Goes on after the answer, which [`Operation`](crate::clipboard::Operation) follows.
    Started,
    /// Copied, and pasted when the window that asked is hidden.
    PastePrepared,
    Completed,
    Failed,
    Cancelled,
    /// It may have happened. Do not do it again by itself.
    Unknown,
}

impl OperationStatus {
    /// Whether nothing comes after it.
    #[must_use]
    pub const fn is_over(self) -> bool {
        !matches!(self, Self::Started)
    }
}

/// What became of one action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationResult {
    /// Never given twice, also not by the next daemon.
    pub id: String,
    pub kind: OperationKind,
    pub status: OperationStatus,
    /// What happened, for people.
    pub message: String,
    /// The file that was made.
    pub path: Option<String>,
    /// What is left, or did not work, although the rest is done.
    pub warning: Option<String>,
    /// Goes up with every state of the same operation.
    pub revision: u64,
}

/// An observation of a daemon: `revision` counts up as long as `epoch` is the same. It orders
/// pages and events of the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seal {
    /// Another one after every start of the daemon.
    pub epoch: String,
    pub revision: u64,
}

/// A window that asked for the clipboard, and where to paste when it is hidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    /// Without a target the content is only copied.
    pub target_available: bool,
    pub expires_in_ms: u64,
    pub state: SessionState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionState {
    Active,
    /// The window is gone. What was prepared is being pasted.
    Hidden,
    /// Nothing is pasted any more: it was, or it did not work, or nothing was prepared.
    Finished,
    Ended,
}

/// A page. At most 200 entries, and none of them has its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// All that match, not only this page.
    pub total: usize,
    /// Names the content of the history. Another number says that it is another one, and not
    /// which came first; that says `seal`.
    pub revision: u64,
    pub generation: u64,
    /// Where this page begins.
    pub offset: usize,
    pub entries: Vec<EntrySummary>,
    /// What is on the clipboard, if the history has it.
    pub current: Option<EntrySummary>,
    /// Where the next page begins, if there is one: of the same kind as what was asked for.
    pub next: Option<Page>,
    pub seal: Seal,
}

/// A page of a search that may still run. It comes as soon as the page is full, or the
/// search is over, or after a moment with what is there. What a search has found keeps its
/// place while the history stays the same: only further entries come after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    pub generation: u64,
    /// Like that of [`History`]. Give it back with the request for the next page.
    pub revision: u64,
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
    pub seal: Seal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRevision {
    /// The same number as in a page.
    pub revision: u64,
    pub seal: Seal,
}

/// Which history there is. Which entries changed is not said: ask again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryState {
    Readable(HistoryRevision),
    /// It cannot be read now. The next state says when it can again, also if it is the same
    /// as before.
    Unreadable(NoHistory),
}

/// Text to edit, whole: larger entries cannot be edited.
#[derive(Debug, Serialize, Deserialize)]
pub struct Edit {
    pub id: String,
    pub entry_id: String,
    pub revision: u64,
    pub mime: String,
    pub value: Secret<String>,
    pub max_bytes: usize,
    pub expires_in_ms: u64,
}

/// The entry is saved. Whether it was also copied is another matter.
#[derive(Debug, Serialize, Deserialize)]
pub struct Committed {
    pub entry: EntryDetails,
    pub publication: Publication,
    /// Only when the commit named a session.
    pub paste: Option<Paste>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Publication {
    pub published: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paste {
    pub session_id: String,
    pub prepared: bool,
    pub message: String,
}

/// What recording was switched to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capture {
    pub paused: bool,
    pub private_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// None while there is no history that can be read: they are stored in it.
    pub history: Option<HistorySettings>,
    /// How many entries there are above the limits. That is only so when a history has lost
    /// its limits and got the default ones. What is recorded next removes them, the oldest
    /// first, so a caller can set higher limits before.
    pub excess: u64,
    /// Why there are no settings of the history, if there are none.
    pub error: Option<String>,
    pub capture: CaptureState,
    /// Why the saved choice whether to record was not used, if it was not. Recording is
    /// paused then, until it is switched on or off again.
    pub load_error: Option<String>,
}

/// How much the history keeps, and how it is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySettings {
    pub max_entries: u32,
    pub max_favorites: u32,
    pub max_entry_bytes: u64,
    /// For all entries together. It cannot be changed.
    pub max_total_bytes: u64,
    pub collapse_self_echoes: bool,
}

/// The settings as they are after a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedSettings {
    pub settings: HistorySettings,
    /// How many entries the new limits removed, and what that does not do. Only if there
    /// were any.
    pub message: Option<String>,
}

/// What is wanted, and what is known to be so. Unless `verified`, nothing here promises that
/// recording is paused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// Send `confirmation` back with `id` to wipe the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Challenge {
    pub id: String,
    pub confirmation: String,
    pub expires_in_ms: u64,
}
