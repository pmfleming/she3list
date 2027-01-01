//! The messages of the clip daemon's socket, `$XDG_RUNTIME_DIR/clip-daemon.sock`.
//!
//! Every request, reply and event is a type here. The daemon writes them and its
//! callers read them, so what one side changes the other does not compile without.
//! The crate only describes: it has no runtime, opens nothing, and knows nothing of
//! how the daemon works.
//!
//! | On the wire | Here |
//! |---|---|
//! | A call and its parameters | the unit structs of [`methods`], with [`params`] |
//! | A reply | [`replies`], with [`model`] |
//! | An event | [`events::Event`] |
//! | A line around these | [`ClientMessage`] and [`ServerMessage`], the same for all daemons |
//!
//! # Calling
//!
//! ```
//! use clip_api::{API, ClientMessage, ServerMessage, methods::HistoryQuery, read_result};
//! use clip_api::params::QueryParams;
//!
//! let page = QueryParams { limit: 50, ..QueryParams::default() };
//! let request = ClientMessage::call::<HistoryQuery>("1", &page, None)?;
//! assert_eq!(
//!     serde_json::to_string(&request)?,
//!     r#"{"id":"1","method":"clipboard.history.query","op":"call","params":{"query":"","generation":0,"limit":50,"cursor_mode":false,"cursor":null}}"#
//! );
//!
//! let line = r#"{"id":"1","kind":"response","ok":true,"response":
//!     {"protocol":"clip-api","version":2,"ok":true,"data":{
//!         "_history":{"epoch":"e","revision":1},
//!         "history":{"total":0,"revision":4,"snapshot_revision":"4","generation":0,
//!             "current":null,"entries":[],"has_more":false,"next_offset":null}}}}"#;
//! if let ServerMessage::Response { result: Ok(reply), .. } = ServerMessage::parse(line)? {
//!     let reply = read_result::<HistoryQuery>(API, reply.get())?;
//!     assert_eq!((reply.history.total, reply.seal.revision), (0, 1));
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Six replies say more beside the field of their response key: `history.query`,
//! `history.search`, `history.revision`, `entry.edit.commit`, `capture.setPaused` and
//! `settings.get`. The result of these methods is the whole body ([`Call::WHOLE_BODY`]).
//!
//! # Large messages
//!
//! The content of an entry, up to 64 MiB, is **never in a reply**:
//!
//! | Reply | At most |
//! |---|---|
//! | `history.query`, `history.search` | 200 entries with a preview of 256 bytes: under 256 KiB |
//! | `entry.details`, `entry.edit.commit` | the first 256 KiB of a text, and 100 files |
//! | `entry.edit.begin` | 256 KiB, the most that can be edited |
//! | `entry.thumbnail`, image as file, screenshot | the path of a file |
//!
//! JSON writes a control character as six bytes, so 256 KiB can become 1.5 MiB. A caller
//! that does not want the text at once reads the reply as
//! [`Box<RawValue>`](serde_json::value::RawValue), as [`ServerMessage`] gives it, and
//! decodes it on another thread; [`model::EntrySummary::byte_size`] and `kind` are known
//! from the page before it asks.
//!
//! Large are the **requests**: `selection.publishText` has the whole text in one line of
//! up to 128 MiB. A caller holds it at least twice, as text and as the line, and the
//! daemon again as line, as value and as bytes. A window must build that line away from its own
//! thread. For content that is a file, [`params::FileSelection`] sends only the path. The
//! D-Bus method `Publish` takes bytes, without JSON around them.
//!
//! What should change, with a new method beside the old one: a caller hands over a large text
//! as an open file or as the path of a private one, as it does for files today, and the line
//! carries only the MIME type, the size and the digest. Then nobody holds the text more than
//! once, and the limit of a request can fall from 128 MiB to that of ordinary messages.
//! For the same reason `entry.edit.commit` need not send back the text it was just given.
//!
//! # What a deletion does
//!
//! `entries.delete` and the action `delete` take entries out of the history and remove the
//! files and thumbnails made of their contents. They do **not** clean the database file: the text of
//! a deleted entry may stay in there until something else is written over it, and so may
//! what an entry said before `entry.edit.commit`. Only a wipe leaves nothing, as it makes
//! a new file. The message of a deletion ends with [`LEFT_AFTER_DELETING`], and a window
//! that asks before it deletes can say the same. That of an edit has [`LEFT_AFTER_EDITING`],
//! and `settings.update` answers with a [message](replies::UpdatedSettings::message) when the
//! new limits removed entries.
//!
//! A wipe clears the clipboard too. It is `ok` once the history is wiped; if something of it is
//! left, or the clipboard is not empty after it, `warning` of the operation says what and why.
//!
//! # Settings
//!
//! [`HistorySettings`](replies::HistorySettings) belong to the history and are stored in it:
//! `settings.get` has none, and an `error` that says why, while there is no history that can
//! be read. Whether to record is the person's choice and known without one; it is in
//! [`CaptureState`](replies::CaptureState), and only there.
//!
//! # Changing a message
//!
//! The other side may be older: the QML shell reads the same socket, and a daemon can
//! run on after its caller was updated.
//!
//! **Without a new version**, a message may get more:
//!
//! * A field of a reply or an event. Readers ignore fields they do not know. The type
//!   gives it `#[serde(default)]`, for replies of an older daemon.
//! * An optional parameter, at the end and with `#[serde(default)]`. An older daemon
//!   ignores it without a word, so a caller must not depend on its effect. The types with
//!   `deny_unknown_fields` refuse parameters they do not know.
//! * A method. An older daemon answers `unsupported-method`.
//! * A stream. An older daemon refuses the **whole** subscription with
//!   `unsupported-stream`; ask again without it.
//! * An event of a stream, an error code, an action, a status, a session state. These are
//!   strings, and readers let unknown ones pass: [`events::Event::parse`] gives `None`,
//!   [`replies::ErrorCode::parse`] too.
//!
//! **With a new version** goes everything else: a field that is renamed, removed, of
//! another type or null where it was not; a parameter that becomes required; and another
//! value of [`model::EntryKind`] or [`replies::RequestKind`], because an older caller
//! cannot read the whole reply then. The version is one number for all daemons,
//! `shelllist_daemon_core::CONTRACT_VERSION`. It is not negotiated: a caller refuses
//! another version, and all parts are updated together. The project has not been released
//! yet, so until then a message may also change without one.
//!
//! `test_support/clip-api-v1.json` is the frozen description of the contract. It is
//! changed by hand and on purpose, never to make a test pass.
//!
//! # The order of the keys
//!
//! On the wire the keys of every object are sorted, because a [`serde_json::Value`]
//! sorts them. GPUI turns on the feature `preserve_order`, which stops that, and Cargo
//! gives it to every package in the same call. So this crate sorts by itself:
//!
//! * Replies, errors and events are sorted when they are made ([`replies::success`],
//!   [`replies::error`], [`events::Event::into_value`]), and so is the [`registry`].
//! * Requests are written key by key in a fixed order. Parameters are in the order their
//!   type declares, and the daemon accepts any.
//!
//! `serde_json::to_string` of a type from here is **not** what is sent: it has the fields
//! in the order they are declared. The daemon stores its settings that way.
//!
//! One thing is not sorted: the cursor of a page is itself a JSON text inside a string.
//! It is for the daemon that made it only.

pub mod events;
pub mod fixtures;
pub mod methods;
pub mod model;
pub mod params;
pub mod replies;

pub use methods::METHODS;
pub use shelllist_daemon_core::{
    ApiError, Call, CallTo, ClientMessage, ClientRequest, ClientRoute, RouteKind, ServerMessage,
    Target, WireError, read_body, read_result,
};

use serde_json::{Value, json};
use shelllist_daemon_core::{ApiIdentity, DaemonEndpoint};

pub const NAME: &str = "clip-api";
pub const VERSION: u8 = shelllist_daemon_core::CONTRACT_VERSION as u8;
pub const API: ApiIdentity = ApiIdentity::new(NAME, VERSION as u32);

/// The socket is `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "clip-daemon";
/// The same messages go over D-Bus, and `Publish`, which takes bytes.
pub const BUS_NAME: &str = "org.laufan.ClipDaemon";
pub const OBJECT_PATH: &str = "/org/laufan/ClipDaemon";
pub const INTERFACE: &str = "org.laufan.ClipDaemon2";
pub const ENDPOINT: DaemonEndpoint =
    DaemonEndpoint::new("clip-daemon", BUS_NAME, OBJECT_PATH, INTERFACE);

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct ClipDaemon;

impl Target for ClipDaemon {
    const API: ApiIdentity = API;
    const SOCKET: &'static str = SOCKET;
}

pub const MAX_QUERY_LIMIT: usize = 200;
pub const MAX_QUERY_BYTES: usize = 4096;
pub const MAX_FILES: usize = 100;
pub const MAX_DELETE_ENTRIES: usize = 5000;
/// The most text that can be edited, and that a reply has of an entry.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// So many operations are remembered, and for so long.
pub const MAX_OPERATIONS: usize = 256;
pub const OPERATION_RETENTION_SECONDS: u64 = 300;
/// What whoever deletes some entries should know. A wipe leaves nothing.
pub const LEFT_AFTER_DELETING: &str = "Deleted text may stay in the database file until \
    something overwrites it; only a wipe of the whole history leaves nothing.";
/// The same for whoever edits an entry.
pub const LEFT_AFTER_EDITING: &str = "What the entry was before may stay in the database file \
    until something overwrites it; only a wipe of the whole history leaves nothing.";
/// What confirms that the history is to be wiped.
pub const WIPE: &str = "WIPE";

pub mod stream {
    pub const HISTORY: &str = "clipboard.history.changed";
    pub const CURRENT: &str = "clipboard.current.changed";
    pub const OPERATION: &str = "clipboard.operation";
    pub const CAPTURE: &str = "clipboard.capture.changed";
    pub const SESSION: &str = "clipboard.session";
}

pub const STREAMS: &[&str] = &[
    stream::HISTORY,
    stream::CURRENT,
    stream::OPERATION,
    stream::CAPTURE,
    stream::SESSION,
];

/// What [`methods::Action`] can do with an entry.
pub mod action {
    pub const COPY: &str = "copy";
    pub const PASTE: &str = "paste";
    pub const IMAGE_AS_FILE: &str = "image-as-file";
    pub const ANNOTATE: &str = "annotate";
    pub const DELETE: &str = "delete";
    pub const FAVORITE: &str = "favorite";
    pub const UNFAVORITE: &str = "unfavorite";
    /// The same as [`FAVORITE`].
    pub const PIN_CURRENT: &str = "pin-current";
    /// Removes generated files. The entry must exist, but is not touched.
    pub const CLEANUP: &str = "cleanup";
    pub const OPEN_URL: &str = "open-url";
    pub const OPEN_FILE: &str = "open-file";
    pub const REVEAL_FILE: &str = "reveal-file";
}

/// The methods and streams as JSON, for callers that are not Rust.
pub fn registry() -> Value {
    let mut registry = json!({
        "protocol": NAME,
        "version": VERSION,
        "methods": methods::Method::ALL.iter().map(|method| method.registry_entry()).collect::<Vec<_>>(),
        "streams": STREAMS.iter().map(|name| events::registry(name)).collect::<Vec<_>>(),
    });
    registry.sort_all_objects();
    registry
}
