//! The messages of the sockets of the five bar daemons: `bar-daemon`,
//! `notification-daemon`, `power-daemon`, `compositor-daemon` and `activity-daemon`.
//!
//! They share one protocol, so this is one crate, with a module for what each daemon has.
//! The daemons write these types and their callers read them, so what one side changes
//! the other does not compile without. The crate only describes: it has no runtime, opens
//! nothing, and knows nothing of how the daemons work.
//!
//! Not every message is here yet. `README.md` has the plan, [`methods`] the methods that
//! are, and [`State::STREAMS`] the streams.
//!
//! | On the wire | Here |
//! |---|---|
//! | A call and its parameters | the unit structs of the modules, such as [`status::MediaOperation`] |
//! | The state of a stream | [`Snapshot`], and [`State`] in an event |
//! | An event | [`events::Event`] |
//! | What every answer has, and refusals | [`replies`] |
//! | A line around these | [`ClientMessage`] and [`ServerMessage`], the same for all daemons |
//!
//! # Calling
//!
//! Each daemon has a socket of its own, and refuses the methods and streams of the others.
//! [`Component`] knows which is whose, and so does the compiler: each of them is also a type,
//! such as [`BarDaemon`], and a connection to it takes only what it answers.
//!
//! ```
//! use bar_api::{
//!     API, ClientMessage, Component, ServerMessage, read_result,
//!     status::{MediaOperation, media::{MediaRequest, operation}},
//! };
//!
//! let play = MediaRequest {
//!     operation: operation::PLAY.into(),
//!     player_id: None,
//!     offset_seconds: None,
//!     mode: None,
//! };
//! let request = ClientMessage::call::<MediaOperation>("1", &play, None)?;
//! assert_eq!(Component::method_owner("media.operation").name(), "bar-daemon");
//! # assert!(serde_json::to_string(&request)?.contains("media.operation"));
//!
//! let line = r#"{"id":"1","kind":"response","ok":true,"response":{"protocol":"bar-api",
//!     "version":2,"ok":true,"data":{"operation":"play","player_id":"org.mpris.MediaPlayer2.a"}}}"#;
//! if let ServerMessage::Response { result: Ok(reply), .. } = ServerMessage::parse(line)? {
//!     let done = read_result::<MediaOperation>(API, reply.get())?;
//!     assert_eq!(done.player_id.as_deref(), Some("org.mpris.MediaPlayer2.a"));
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # State
//!
//! Every stream carries the whole state of its subject. A subscription begins with an
//! event `subscribed`, so a caller that subscribes needs no snapshot; one that lost events
//! (`gap`) does. States also come beside replies, see [`replies::read_snapshot`]. As these
//! can overtake one another, every state is [`Published`] with an epoch and a revision.
//!
//! # Changing a message
//!
//! The rules are those of `app-api`: a message may get more without a new version, and
//! readers let pass what they do not know. Four things are different here:
//!
//! * A field of a **state** needs `#[serde(default)]` even inside the daemon, which reads
//!   its own state back when a monitor failed.
//! * An enum of a state is closed. Another value of it needs a new version, because an
//!   older caller cannot read the whole state then.
//! * Some types are closed, with `deny_unknown_fields`, because they are also parameters or
//!   saved: places, the agenda, the policy of sleep, layouts and profiles of displays, the
//!   settings of notifications. An older caller cannot read them with another field. A theme can only get colours.
//! * Refusals of wrong parameters name the type (`expected struct MediaRequest`). So the
//!   types of parameters keep their names, however they look.
//!
//! `test_support/wire-v2.txt` has the frozen text of every message. It is changed by hand
//! and on purpose, never to make a test pass.
//!
//! # The order of the keys
//!
//! On the wire the keys of every object are sorted, because a [`serde_json::Value`] sorts
//! them. GPUI turns on the feature `preserve_order`, which stops that, and Cargo gives it
//! to every package in the same call. So replies, refusals, events and the entries of the
//! contract are sorted here when they are made. `serde_json::to_string` of a type from
//! here is **not** what is sent.
//!
//! This holds for what this crate gives. The daemons still change some of it, such as the
//! state of a monitor that failed, and leave the order to `serde_json`. So they are never
//! built with the feature, and a test in `bar-daemon-core` fails when they are.

pub mod activity;
pub mod component;
pub mod displays;
pub mod events;
pub mod fixtures;
pub mod notifications;
pub mod params;
pub mod power;
pub mod publication;
pub mod replies;
pub mod snapshot;
pub mod status;
pub mod stream;

pub use component::{
    ActivityDaemon, BarDaemon, Component, CompositorDaemon, NotificationDaemon, PowerDaemon,
};
pub use params::NoParams;
pub use publication::{Publication, Published};
pub use shelllist_daemon_core::{
    ApiError, Call, CallError, CallTo, ClientMessage, ClientRequest, ClientRoute, RouteKind,
    ServerMessage, Target, WireError, read_body, read_result,
};
pub use snapshot::{ReadSnapshot, Snapshot, SnapshotParams, State};

use serde_json::Value;
use shelllist_daemon_core::{ApiIdentity, MethodPolicy};

pub const NAME: &str = "bar-api";
pub const VERSION: u8 = shelllist_daemon_core::CONTRACT_VERSION as u8;
pub const API: ApiIdentity = ApiIdentity::new(NAME, VERSION as u32);

/// Where every daemon answers on D-Bus, at its own [`Component::bus_name`].
pub const OBJECT_PATH: &str = "/org/laufan/BarDaemon";
pub const INTERFACE: &str = "org.laufan.BarDaemon2";

/// All streams, also those without a type here.
pub const STREAMS: &[&str] = &stream::NAMES;

macro_rules! modules {
    ($($($module:ident)::+),+) => {
        /// The methods that are declared here.
        pub fn methods() -> impl Iterator<Item = &'static str> {
            [$($($module)::+::METHODS),+].into_iter().flatten().copied()
        }

        /// The entry of a method in the published contract, with sorted keys. `None` for
        /// a method that is not declared here.
        pub fn method_entry(name: &str) -> Option<Value> {
            let mut entry = None;
            $(entry = entry.or_else(|| Some($($module)::+::Method::parse(name)?.registry_entry()));)+
            if let Some(entry) = &mut entry {
                entry.sort_all_objects();
            }
            entry
        }

        /// The limits of a method, for the few that declare them.
        pub fn method_policy(name: &str) -> Option<MethodPolicy> {
            None$(.or_else(|| $($module)::+::Method::parse(name)?.policy()))+
        }

        /// The [`Target::SOCKET`] of each daemon that answers a method. Empty for a
        /// method that is not declared here.
        pub fn method_sockets(name: &str) -> &'static [&'static str] {
            $(if $($module)::+::METHODS.contains(&name) {
                return $($module)::+::SOCKETS;
            })+
            &[]
        }

        /// Parameters that a daemon can read. `None` for a method that is not declared here.
        pub fn method_example(name: &str) -> Option<Value> {
            None$(.or_else(|| Some($($module)::+::Method::parse(name)?.example())))+
        }

        /// Reads parameters as the daemon does, and does nothing with them.
        pub fn check_params(name: &str, params: Value) -> Result<(), CallError> {
            $(if $($module)::+::METHODS.contains(&name) {
                return $($module)::+::Request::decode(name, params).map(drop);
            })+
            Err(CallError::UnknownMethod)
        }
    };
}

modules!(
    snapshot,
    status,
    activity,
    displays,
    notifications,
    power::battery,
    power::operations,
    power::profile,
    power::sleep
);
