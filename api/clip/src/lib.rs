//! The messages of the clip daemon's socket, `$XDG_RUNTIME_DIR/clip-daemon.sock`.
//!
//! Every request, answer and event is a type here. The daemon writes them and its callers
//! read them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of how the daemon works.
//!
//! | On the socket | Here |
//! |---|---|
//! | A method, a stream | the unit structs of [`clipboard`] |
//! | Parameters | [`params`] |
//! | Results and states | [`model`] |
//! | What only one method refuses | [`refusals`] |
//! | Everything around these | [`shelllist_daemon_core::socket`], the same for all daemons |
//!
//! # Calling
//!
//! The shell has `client::FrameClient`, and a program without a runtime has
//! [`BlockingCaller`](shelllist_daemon_core::BlockingCaller):
//!
//! ```no_run
//! use std::{path::Path, time::Duration};
//! use clip_api::{ClipDaemon, clipboard::{HistoryQuery, PublishText}};
//! use clip_api::params::{PublishTextParams, QueryParams};
//! use shelllist_daemon_core::{BlockingCaller, socket::Secret};
//!
//! let long = Duration::from_secs(5);
//! let socket = Path::new("/run/user/1000/clip-daemon.sock");
//! let mut daemon = BlockingCaller::connect(ClipDaemon, socket, long)?;
//! let text = Secret::new("made up".to_owned());
//! daemon.call::<PublishText>(&PublishTextParams { text }, long).unwrap();
//! let page = daemon.call::<HistoryQuery>(&QueryParams::default(), long).unwrap();
//! println!("{} entries", page.total);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Whose it is
//!
//! A paste session, an edit, the permission to wipe and an operation belong to the
//! connection that they were begun on. Another one is told that there is no such thing, and
//! they end with their connection. What is being written at that moment is written.
//!
//! What a method did is its answer, and no stream repeats it. Only an annotation and an
//! interactive screenshot go on after the answer: [`clipboard::Operation`] follows it, to the
//! end.
//!
//! # Large messages
//!
//! The content of an entry, up to 64 MiB, is **never in an answer**:
//!
//! | Answer | At most |
//! |---|---|
//! | `HistoryQuery`, `HistorySearch` | [`MOST_PAGE_BYTES`]: 200 entries with a preview of 256 bytes |
//! | `Details`, `EditBegin`, `EditCommit` | [`MOST_TEXT_BYTES`]: the first 256 KiB of a text, and 100 files of at most [`MOST_FILES_BYTES`] |
//! | `Thumbnail`, an image as a file | the path of a file |
//!
//! Large are the **requests**: `Publish` and `PublishText` have the whole content, up to
//! [`MAX_CONTENT_BYTES`]. A window must write one away from its own thread. For content that is
//! a file, [`params::FileSelection`] sends only the path.
//!
//! # What must not be seen
//!
//! A content that is sent whole is a [`Secret`](shelllist_daemon_core::socket::Secret), and so
//! are the names and [paths](params::FilePath) of its files. The preview of an entry and the text
//! of a search are texts like others: a window shows both, and keeps and compares whole pages,
//! so each of its uses would be one that reveals. `{:?}` shows only how long they are.
//!
//! # What a deletion does
//!
//! `DeleteEntries` and the action `Delete` take entries out of the history and remove the
//! files and thumbnails made of their contents. They do **not** clean the database file: the
//! text of a deleted entry may stay in there until something else is written over it, and so
//! may what an entry said before `EditCommit`. Only a wipe leaves nothing, as it makes a new
//! file. The message of a deletion ends with [`LEFT_AFTER_DELETING`], and a window that asks
//! before it deletes can say the same. That of an edit has [`LEFT_AFTER_EDITING`], and
//! `UpdateSettings` answers with a [message](model::UpdatedSettings::message) when the new
//! limits removed entries.
//!
//! A wipe clears the clipboard too. It is done once the history is wiped; if something of it
//! is left, or the clipboard is not empty after it, `warning` of the operation says what and
//! why.
//!
//! # Settings
//!
//! [`HistorySettings`](model::HistorySettings) belong to the history and are stored in it:
//! `GetSettings` has none, and an `error` that says why, while there is no history that can
//! be read. Whether to record is the person's choice and known without one; it is in
//! [`CaptureState`](model::CaptureState), and only there.
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers. What may not be in a type is said by the tests that the
//! declaration writes. The daemon stores none of these types.

pub mod clipboard;
pub mod examples;
pub mod model;
pub mod params;
pub mod refusals;

use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [clipboard];
    sources: ["src"];
}

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct ClipDaemon;

impl Daemon for ClipDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "clip-daemon";
}

pub const MAX_QUERY_LIMIT: usize = 200;
pub const MAX_QUERY_BYTES: usize = 4096;
pub const MAX_FILES: usize = 100;
pub const MAX_DELETE_ENTRIES: usize = 5000;
/// The most text that can be edited, and that an answer has of an entry.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// The most that can be on the clipboard, and that an entry can have.
pub const MAX_CONTENT_BYTES: usize = 64 * 1024 * 1024;
/// So many operations are remembered, and for so long.
pub const MAX_OPERATIONS: usize = 256;
pub const OPERATION_RETENTION_SECONDS: u64 = 300;

/// The most bytes of an answer with a page. It has room for 200 entries and the current one
/// with the longest preview, type and name that the daemon gives.
pub const MOST_PAGE_BYTES: usize = 256 * 1024;
/// The most bytes of an answer with the content of one entry: its text, the files that it
/// names, and [`MOST_BESIDE_BYTES`] for everything else.
pub const MOST_TEXT_BYTES: usize = MAX_TEXT_BYTES + MOST_FILES_BYTES + MOST_BESIDE_BYTES;
/// The most bytes of the files in an answer. A text of 256 KiB can be a list of files. An
/// address writes some bytes as three (`{` is `%7B`), and the name of a file that is not on
/// this computer is the last part of its address: six times the text, and room for the rest of
/// 100 files. No address is known that grows more. If one does, the daemon leaves out that file
/// and those after it.
pub const MOST_FILES_BYTES: usize = 6 * MAX_TEXT_BYTES + MAX_FILES * MOST_BESIDE_FILE_BYTES;
/// What a file has in an answer beside its name and its address.
pub const MOST_BESIDE_FILE_BYTES: usize = 32;
/// The entry itself, the size of its picture and what became of an edit.
pub const MOST_BESIDE_BYTES: usize = 64 * 1024;
/// The most bytes of a request with a content: that and its type.
pub const MOST_PUBLISHED_BYTES: usize = MAX_CONTENT_BYTES + 1024;

/// What whoever deletes some entries should know. A wipe leaves nothing.
pub const LEFT_AFTER_DELETING: &str = "Deleted text may stay in the database file until \
    something overwrites it; only a wipe of the whole history leaves nothing.";
/// The same for whoever edits an entry.
pub const LEFT_AFTER_EDITING: &str = "What the entry was before may stay in the database file \
    until something overwrites it; only a wipe of the whole history leaves nothing.";
/// What confirms that the history is to be wiped.
pub const WIPE: &str = "WIPE";

/// For `{:?}` of what must not reach a log.
struct Hidden<'a>(&'a str);

impl std::fmt::Debug for Hidden<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<{} bytes>", self.0.len())
    }
}
