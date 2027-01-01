//! The messages of the app daemon's socket, `$XDG_RUNTIME_DIR/app-daemon.sock`.
//!
//! Every request, reply and event is a type here. The daemon writes them and its
//! callers read them, so what one side changes the other does not compile without.
//! The crate only describes: it has no runtime, opens nothing, and knows nothing of
//! how the daemon works.
//!
//! | On the wire | Here |
//! |---|---|
//! | A call and its parameters | the unit structs of [`methods`], with [`params`] |
//! | A reply | [`replies`], with [`model`] and [`software`] |
//! | An event | [`events::Event`] |
//! | Whether the daemon can keep its data | [`persistence`], the same for all daemons |
//! | A line around these | [`ClientMessage`] and [`ServerMessage`], the same for all daemons |
//!
//! # Calling
//!
//! ```
//! use app_api::{API, ClientMessage, ServerMessage, methods::Revision, read_result};
//!
//! let request = ClientMessage::call::<Revision>("1", &serde_json::json!({}), None)?;
//! assert_eq!(
//!     serde_json::to_string(&request)?,
//!     r#"{"id":"1","method":"applications.revision","op":"call","params":{}}"#
//! );
//!
//! let line = r#"{"id":"1","kind":"response","ok":true,
//!     "response":{"protocol":"app-api","version":2,"ok":true,"data":{"revision":41}}}"#;
//! if let ServerMessage::Response { result: Ok(reply), .. } = ServerMessage::parse(line)? {
//!     assert_eq!(read_result::<Revision>(API, reply.get())?, 41);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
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
//! * An optional parameter, with `#[serde(default)]`. An older daemon ignores it without
//!   a word, so a caller must not depend on its effect. Only `applications.catalog` and
//!   `applications.operation.status` refuse parameters they do not know.
//! * A method. An older daemon answers `unsupported-method`.
//! * A stream. An older daemon refuses the **whole** subscription with
//!   `unsupported-stream`; ask again without it.
//! * An event of a stream, an error code, an operation status. These are strings, and
//!   readers let unknown ones pass: [`events::Event::parse`] gives `None`,
//!   [`replies::ErrorCode::parse`] too.
//!
//! **With a new version** goes everything else: a field that is renamed, removed, of
//! another type or null where it was not; a parameter that becomes required; and another
//! value of the enums [`model::PlacementStatus`], [`software::UpdateRoute`],
//! [`software::ReleaseState`] and [`replies::RequestKind`], because an older caller
//! cannot read the whole reply then. The version is one number for all daemons,
//! `shelllist_daemon_core::CONTRACT_VERSION`. It is not negotiated: a caller refuses
//! another version, and all parts are updated together. The same holds for the enums of
//! [`persistence`], except that they are declared once for every daemon.
//!
//! Any of these changes `test_support/app-api-v1.json`, the frozen description of the
//! contract. That file is changed by hand and on purpose, never to make a test pass.
//!
//! Some of these types are also stored. The daemon keeps [`software::Record`] and
//! [`model::HistoricalResourceUsage`] as JSON in its database,
//! so they must go on reading what an older version of themselves wrote.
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
//! in the order they are declared, with or without the feature. The daemon stores
//! records that way.
//!
//! One thing does depend on the feature. When a call has several wrong parameters, the
//! error message names the first one, in the order of the [`serde_json::Value`] that
//! [`methods::Request::decode`] reads. Only the daemon reads calls, only people read that
//! text, and the daemon is never built together with GPUI.

pub mod events;
pub mod examples;
pub mod fixtures;
pub mod methods;
pub mod model;
pub mod params;
pub mod projection;
pub mod replies;
pub mod software;

pub use methods::METHODS;
pub use shelllist_daemon_core::{
    ApiError, Call, CallTo, ClientMessage, ClientRequest, ClientRoute, RouteKind, ServerMessage,
    Target, WireError, persistence, read_body, read_result,
};

use serde_json::{Value, json};
use shelllist_daemon_core::{ApiIdentity, DaemonEndpoint};

pub const NAME: &str = "app-api";
pub const VERSION: u8 = shelllist_daemon_core::CONTRACT_VERSION as u8;
pub const API: ApiIdentity = ApiIdentity::new(NAME, VERSION as u32);

/// The socket is `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "app-daemon";
/// The same messages go over D-Bus.
pub const BUS_NAME: &str = "org.laufan.AppDaemon";
pub const OBJECT_PATH: &str = "/org/laufan/AppDaemon";
pub const INTERFACE: &str = "org.laufan.AppDaemon2";
pub const ENDPOINT: DaemonEndpoint =
    DaemonEndpoint::new("app-daemon", BUS_NAME, OBJECT_PATH, INTERFACE);

/// The name of the usage history in [`persistence::Persistence::parts`].
pub const PERSISTENCE_HISTORY: &str = "history";

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct AppDaemon;

impl Target for AppDaemon {
    const API: ApiIdentity = API;
    const SOCKET: &'static str = SOCKET;
}

pub mod stream {
    pub const APPLICATIONS: &str = "applications.changed";
    pub const WINDOWS: &str = "windows.changed";
    pub const OPERATION: &str = "applications.operation";
    pub const CATALOG: &str = "applications.catalog.changed";
    pub const PERSISTENCE: &str = "applications.persistence.changed";
    /// The usage of the applications was read again. Whoever is subscribed to this one
    /// **watches**: the daemon reads every two seconds and keeps the history finely for
    /// as long as at least one subscription lives. So subscribe when the usage becomes
    /// visible, and cancel when it no longer is. The end of the connection cancels too.
    pub const RESOURCES: &str = "applications.resources.changed";
}

pub const STREAMS: &[&str] = &[
    stream::APPLICATIONS,
    stream::WINDOWS,
    stream::OPERATION,
    stream::PERSISTENCE,
    stream::CATALOG,
    stream::RESOURCES,
];

/// Opaque revisions cross JSON into JavaScript; retain exact integer round trips.
pub const fn json_revision(value: u64) -> u64 {
    value & ((1_u64 << 53) - 1)
}

/// The contract as JSON schemas, for callers that are not Rust.
pub fn registry() -> Value {
    let mut registry = json!({
        "methods": methods::Method::ALL.iter().map(|method| method.registry_entry()).collect::<Vec<_>>(),
        "streams": STREAMS.iter().map(|name| events::registry(name)).collect::<Vec<_>>()
    });
    registry.sort_all_objects();
    registry
}
