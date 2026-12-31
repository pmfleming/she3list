//! What the clipboard history consists of, as it is sent.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageMetadata {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FilePreview {
    pub display_name: String,
    pub uri: String,
    pub exists: bool,
    pub operation: String,
}

/// `text` is at most 256 KiB, the start of the entry when `preview_truncated`. The rest
/// of a larger entry, and the bytes of an image, are never sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryDetails {
    pub entry: EntrySummary,
    pub text: Option<String>,
    pub files: Vec<FilePreview>,
    pub image: Option<ImageMetadata>,
    pub preview_truncated: bool,
}

/// The picture is a PNG file at `path`, not in the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryThumbnail {
    pub entry_id: String,
    pub revision: u64,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

/// The outcome of one action. `status` is one of [`status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OperationResult {
    pub id: String,
    pub action: String,
    pub status: String,
    pub message: String,
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl OperationResult {
    pub fn with_id(id: String, action: &str, status: &str, message: &str) -> Self {
        Self {
            id,
            action: action.into(),
            status: status.into(),
            message: message.into(),
            path: None,
            warning: None,
        }
    }
}

/// The states of an operation, which are also the names of its events.
pub mod status {
    /// Goes on after the reply. Ask for its status, or wait for its event.
    pub const STARTED: &str = "started";
    /// Copied, and pasted when the window that asked is hidden.
    pub const PASTE_PREPARED: &str = "paste-prepared";
    pub const COMPLETED: &str = "completed";
    pub const FAILED: &str = "failed";
    pub const CANCELLED: &str = "cancelled";
    /// It may have happened. Do not do it again by itself.
    pub const UNKNOWN: &str = "unknown";

    pub const ALL: &[&str] = &[
        STARTED,
        PASTE_PREPARED,
        COMPLETED,
        FAILED,
        CANCELLED,
        UNKNOWN,
    ];
}

/// An observation of a daemon: `revision` counts up as long as `epoch` is the same.
/// Beside a history it orders pages and events; beside an operation, its states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Seal {
    /// Another one after every start of the daemon.
    pub epoch: String,
    pub revision: u64,
}

/// An [`OperationResult`] as it is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Operation {
    #[serde(flatten)]
    pub result: OperationResult,
    #[serde(rename = "_publication")]
    pub publication: Seal,
}
