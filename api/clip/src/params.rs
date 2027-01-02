//! What the methods take.
use std::{
    ffi::OsStr,
    fmt,
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error, Visitor},
};
use shelllist_daemon_core::socket::Secret;
use zeroize::Zeroize;

use crate::Hidden;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionParams {
    pub session_id: String,
}

/// Where a page begins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Page {
    /// The first page. The answer has the cursor of the next one.
    #[default]
    First,
    /// The page after that, in the same history. Once that has changed there is none.
    After(Cursor),
    /// Whatever stands there now, also when the history has changed since the page before.
    At(usize),
}

/// The place after a page. It comes from the daemon and is given back as it is. It is good
/// for two minutes, for the same question on the same connection, and only while the history
/// stays as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub revision: u64,
    pub offset: usize,
    /// In seconds since the daemon was started.
    pub expires: u64,
    /// The question that it is for. Every start of the daemon counts them differently.
    pub question: u64,
}

/// A page of the history.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryParams {
    /// At most [`crate::MAX_QUERY_BYTES`]. Finds a literal part of the text, in any case.
    pub query: String,
    /// Comes back in the answer, to tell a late page from the one that is wanted.
    pub generation: u64,
    pub page: Page,
    /// At most [`crate::MAX_QUERY_LIMIT`].
    pub limit: usize,
}

impl Default for QueryParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            generation: 0,
            page: Page::First,
            limit: 100,
        }
    }
}

impl fmt::Debug for QueryParams {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("QueryParams")
            .field("query", &Hidden(&self.query))
            .field("generation", &self.generation)
            .field("page", &self.page)
            .field("limit", &self.limit)
            .finish()
    }
}

/// A page of what a search has found by now; see [`crate::model::Search`]. Ask again with the
/// same text for what it has found since. Another text, or closing the connection, ends it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchParams {
    /// Like that of [`QueryParams`]. Without a text this is the whole history.
    pub query: String,
    /// Comes back in the answer, to tell a late page from the one that is wanted.
    pub generation: u64,
    pub offset: usize,
    /// At most [`crate::MAX_QUERY_LIMIT`].
    pub limit: usize,
    /// That of the page before. If the history has changed since, the answer is
    /// [`CursorOver`](crate::refusals::NoPage::CursorOver), and the search has to be read from
    /// its first page again.
    pub revision: Option<u64>,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            generation: 0,
            offset: 0,
            limit: 100,
            revision: None,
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
            .field("revision", &self.revision)
            .finish()
    }
}

/// With a `revision` the entry must still be as it was then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryParams {
    pub entry_id: String,
    pub revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThumbnailParams {
    pub entry_id: String,
    pub revision: Option<u64>,
    /// The longer side in pixels, from 32 to 1024. What is beyond these is taken for the
    /// nearer one, and nothing for 512.
    pub edge: Option<u32>,
}

/// What can be done with an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryAction {
    Copy,
    Paste,
    ImageAsFile,
    /// Opens the picture in an editor. Goes on after the answer.
    Annotate,
    Delete,
    Favorite,
    Unfavorite,
    /// Removes generated files. The entry must exist, but is not touched.
    Cleanup,
    OpenUrl,
    OpenFile,
    RevealFile,
}

impl EntryAction {
    pub const ALL: [Self; 11] = [
        Self::Copy,
        Self::Paste,
        Self::ImageAsFile,
        Self::Annotate,
        Self::Delete,
        Self::Favorite,
        Self::Unfavorite,
        Self::Cleanup,
        Self::OpenUrl,
        Self::OpenFile,
        Self::RevealFile,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionParams {
    pub entry_id: String,
    pub revision: u64,
    pub action: EntryAction,
    /// Needed for `Paste` and `ImageAsFile`.
    pub session_id: Option<String>,
    /// Which file of the entry to open or reveal. The first one without it.
    pub file_index: Option<usize>,
}

impl ActionParams {
    pub fn of(entry_id: impl Into<String>, revision: u64, action: EntryAction) -> Self {
        Self {
            entry_id: entry_id.into(),
            revision,
            action,
            session_id: None,
            file_index: None,
        }
    }
}

/// An entry as it was seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryTarget {
    pub opaque_id: String,
    pub expected_revision: u64,
}

/// All of them or none. At most [`crate::MAX_DELETE_ENTRIES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteEntriesParams {
    pub entries: Vec<EntryTarget>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EditCommitParams {
    pub edit_id: String,
    pub value: Secret<String>,
    /// To paste it too, when the window is hidden.
    pub paste_session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditCancelParams {
    pub edit_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseParams {
    pub paused: bool,
    /// Whether a pause is shown as private. Nothing else depends on it.
    pub private_mode: bool,
}

/// At most 16384 pixels on a side and 32 megapixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenshotMode {
    Region,
    Screen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveScreenshot {
    pub mode: ScreenshotMode,
    pub annotate: bool,
}

/// Any content, whole, up to the size of an entry; see the crate documentation about large
/// messages.
#[derive(Debug, Serialize, Deserialize)]
pub struct PublishParams {
    /// Such as `image/png`. At most 255 characters.
    pub mime: String,
    pub bytes: Secret<Content>,
}

/// The bytes of a clipboard content. A plain list of bytes goes through the socket one by one,
/// and is copied as it grows, which leaves pieces of a secret behind. This is copied once.
#[derive(Clone, PartialEq, Eq)]
pub struct Content(Vec<u8>);

impl From<Vec<u8>> for Content {
    fn from(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

impl AsRef<[u8]> for Content {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Zeroize for Content {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl Serialize for Content {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_bytes(Whole)
    }
}

struct Whole;

impl Visitor<'_> for Whole {
    type Value = Content;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("bytes")
    }

    fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Content, E> {
        Ok(Content(bytes.to_vec()))
    }
}

/// The path of a file, as the bytes that it is: a name on Linux need not be a text. What was
/// copied can be a file, so its path is content and a [`Secret`]. Clones share the one there is.
#[derive(Debug, Clone)]
pub struct FilePath(Arc<Secret<Content>>);

impl FilePath {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let bytes = path.into().into_os_string().into_vec();
        Self(Arc::new(Secret::new(Content(bytes))))
    }

    /// The path. Use it where it stands, and do not keep it.
    #[must_use]
    pub fn reveal_secret(&self) -> &Path {
        Path::new(OsStr::from_bytes(self.0.reveal_secret().as_ref()))
    }
}

impl PartialEq for FilePath {
    fn eq(&self, other: &Self) -> bool {
        self.0.reveal_secret() == other.0.reveal_secret()
    }
}

impl Eq for FilePath {}

impl Serialize for FilePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for FilePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Secret::deserialize(deserializer).map(Arc::new).map(Self)
    }
}

/// The same for a text.
#[derive(Debug, Serialize, Deserialize)]
pub struct PublishTextParams {
    pub text: Secret<String>,
}

/// A password: 1 to 256 bytes, never kept in the history. `expiry_seconds` is 0 for no
/// end, or 10 to 300.
#[derive(Serialize, Deserialize)]
pub struct SensitiveTextParams {
    pub text: Secret<String>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileSelectionOperation {
    Copy,
    Cut,
}

/// At most [`crate::MAX_FILES`] absolute paths. The files themselves are not sent. A `..` is
/// followed as a program would that opens the path; refused if that leads nowhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSelection {
    pub operation: FileSelectionOperation,
    pub paths: Vec<FilePath>,
}

/// What is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsUpdate {
    /// From 1 to 100000.
    pub max_entries: Option<u32>,
    /// From 1 to 10000.
    pub max_favorites: Option<u32>,
    /// From 64 KiB to 64 MiB.
    pub max_entry_bytes: Option<u64>,
    pub collapse_self_echoes: Option<bool>,
}

/// `response` is the word in the challenge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WipeParams {
    pub challenge_id: String,
    pub response: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationParams {
    pub operation_id: String,
}
