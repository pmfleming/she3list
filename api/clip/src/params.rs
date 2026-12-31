//! What the methods take.
//!
//! Fields are declared in the order in which a refusal counts them, and some types keep
//! an odd name: `serde` puts both into the text of a refusal, which the frozen messages
//! hold on to.
use std::{fmt, path::PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const fn is_false(value: &bool) -> bool {
    !*value
}

const fn is_zero(value: &usize) -> bool {
    *value == 0
}

const fn default_query_limit() -> usize {
    100
}

/// Clipboard content in a message must not reach a log by way of `{:?}`.
struct Hidden<'a>(&'a str);
impl fmt::Debug for Hidden<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "<{} bytes>", self.0.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionParams {
    pub session_id: String,
}

/// A page of the history. Either by `offset`, or with `cursor_mode`, where the reply
/// has the cursor of the next page and refuses it once the history has changed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryParams {
    /// At most [`crate::MAX_QUERY_BYTES`]. Finds a literal part of the text, in any case.
    #[serde(default)]
    pub query: String,
    /// Comes back in the reply, to tell a late page from the one that is wanted.
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: usize,
    /// At most [`crate::MAX_QUERY_LIMIT`].
    #[serde(default = "default_query_limit")]
    pub limit: usize,
    #[serde(default)]
    pub cursor_mode: bool,
    pub cursor: Option<String>,
}

impl Default for QueryParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            generation: 0,
            offset: 0,
            limit: default_query_limit(),
            cursor_mode: false,
            cursor: None,
        }
    }
}

impl fmt::Debug for QueryParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QueryParams")
            .field("query", &Hidden(&self.query))
            .field("generation", &self.generation)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .field("cursor_mode", &self.cursor_mode)
            .field("cursor", &self.cursor.is_some())
            .finish()
    }
}

/// A page of what a search has found by now; see [`crate::replies::Search`]. Ask again
/// with the same text for what it has found since. Another text, or closing the
/// connection, ends it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchParams {
    /// Like that of [`QueryParams`]. Without a text this is the whole history.
    #[serde(default)]
    pub query: String,
    /// Comes back in the reply, to tell a late page from the one that is wanted. Count it up
    /// with every new text.
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: usize,
    /// At most [`crate::MAX_QUERY_LIMIT`].
    #[serde(default = "default_query_limit")]
    pub limit: usize,
    /// That of the page before. If the history has changed since, the request is refused as
    /// `stale-cursor`, and the search has to be read from its first page again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_revision: Option<String>,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            generation: 0,
            offset: 0,
            limit: default_query_limit(),
            snapshot_revision: None,
        }
    }
}

impl fmt::Debug for SearchParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SearchParams")
            .field("query", &Hidden(&self.query))
            .field("generation", &self.generation)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .field("snapshot_revision", &self.snapshot_revision)
            .finish()
    }
}

/// `edge` is the longer side of a thumbnail in pixels, 32 to 1024. Others ignore it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryParams {
    pub entry_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActionParams {
    pub entry_id: String,
    pub revision: u64,
    /// One of [`crate::action`].
    pub action: String,
    /// Needed to paste.
    pub session_id: Option<String>,
    /// Which file of the entry to open. The first one without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryTarget {
    #[serde(rename = "entry_id")]
    pub opaque_id: String,
    #[serde(rename = "revision")]
    pub expected_revision: u64,
}

/// All of them or none. At most [`crate::MAX_DELETE_ENTRIES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteEntriesParams {
    pub entries: Vec<EntryTarget>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditCommitParams {
    pub edit_id: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_session_id: Option<String>,
}

impl fmt::Debug for EditCommitParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EditCommitParams")
            .field("edit_id", &self.edit_id)
            .field("value", &Hidden(&self.value))
            .field("paste_session_id", &self.paste_session_id)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditCancelParams {
    pub edit_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PauseParams {
    pub paused: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub private_mode: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenshotRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenshotMode {
    Region,
    Screen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteractiveScreenshot {
    pub mode: ScreenshotMode,
    #[serde(default)]
    pub annotate: bool,
}

/// The whole text is in the message, up to the size of an entry; see the crate
/// documentation about large messages.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishTextParams {
    pub text: String,
}

impl fmt::Debug for PublishTextParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PublishTextParams")
            .field("text", &Hidden(&self.text))
            .finish()
    }
}

/// A password: 1 to 256 bytes, never kept in the history. `expiry_seconds` is 0 for no
/// end, or 10 to 300.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SensitiveTextParams {
    pub text: String,
    pub expiry_seconds: u16,
}

impl fmt::Debug for SensitiveTextParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not even its length.
        formatter
            .debug_struct("SensitiveTextParams")
            .field("expiry_seconds", &self.expiry_seconds)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileSelectionOperation {
    Copy,
    Cut,
}

impl FileSelectionOperation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Cut => "cut",
        }
    }
}

/// At most [`crate::MAX_FILES`] absolute paths. The files themselves are not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileSelection {
    pub operation: FileSelectionOperation,
    pub paths: Vec<PathBuf>,
}

/// What is left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_entries: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_favorites: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_entry_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapse_self_echoes: Option<bool>,
}

/// `response` is the word in the challenge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WipeParams {
    pub challenge_id: String,
    pub response: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub operation_id: String,
}

/// A refusal names the type `Status`, as it always did.
pub type OperationStatusParams = Status;
