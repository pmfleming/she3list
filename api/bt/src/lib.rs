//! The messages of the Bluetooth daemon's socket, `$XDG_RUNTIME_DIR/bt-daemon.sock`.
//!
//! Every request, reply and event is a type here. The daemon writes them and its
//! callers read them, so what one side changes the other does not compile without.
//! The crate only describes: it has no runtime, opens nothing, and knows nothing of BlueZ.
//!
//! | On the wire | Here |
//! |---|---|
//! | A call and its parameters | the unit structs of [`methods`], with [`params`] |
//! | A reply | [`replies`], with [`model`], [`audio`] and [`requests`] |
//! | An event | [`events::Event`] |
//! | A line around these | [`ClientMessage`] and [`ServerMessage`], the same for all daemons |
//!
//! # Calling
//!
//! ```
//! use bt_api::{API, ClientMessage, ServerMessage, read_result};
//! use bt_api::methods::{OperateDevice, Power};
//! use bt_api::params::{DeviceOperation, DeviceOperationParams, SetPowered};
//!
//! let on = SetPowered { adapter_key: Some("adapter-1".into()), powered: true };
//! let request = ClientMessage::call::<Power>("1", &on, None)?;
//! assert_eq!(
//!     serde_json::to_string(&request)?,
//!     r#"{"id":"1","method":"bluetooth.setPowered","op":"call","params":{"adapter_key":"adapter-1","powered":true}}"#
//! );
//!
//! // The policy of the device decides what is left out here.
//! let connect = DeviceOperation::Connect {
//!     power_on: None.into(),
//!     trust: None.into(),
//!     wait_for_services: None.into(),
//! };
//! let connect = DeviceOperationParams { key: "device-1".into(), operation: connect };
//! let request = ClientMessage::call::<OperateDevice>("2", &connect, None)?;
//! assert!(serde_json::to_string(&request)?.contains(r#""operation":"connect""#));
//!
//! let line = r#"{"id":"2","kind":"response","ok":true,"response":
//!     {"protocol":"bt-api","version":2,"ok":true,"data":{"operation":{
//!         "event":"queued","request_id":"operation-1","revision":1,"device_key":"device-1",
//!         "operation":"connect","state":"queued","stage":"queued"}}}}"#;
//! if let ServerMessage::Response { result: Ok(reply), .. } = ServerMessage::parse(line)? {
//!     let operation = read_result::<OperateDevice>(API, reply.get())?;
//!     assert_eq!((operation.stage.as_ref(), operation.revision), ("queued", 1));
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Six methods say more beside the field of their response key: `snapshot`, `scan`,
//! `adapter.update`, `audio.snapshot`, `audio.setProfile` and `audio.setDefault`. The result
//! of these is the whole body ([`Call::WHOLE_BODY`]).
//!
//! # Following a request
//!
//! `device.operation`, `scan` and `obex.send` answer at once with a `request_id`; what
//! becomes of it comes as events that carry it. On the socket the framework sorts events by
//! that identity, and this has three effects that D-Bus does not have:
//!
//! * A connection gets the events of a request only if **it** was given the identity in a
//!   reply. So it does not see the scans of others, nor any transfer that comes in, although
//!   both are published to every subscriber. `bluetooth.requests.snapshot` has the scans.
//! * After the first `completed`, `failed` or `cancelled` nothing more comes. A transfer
//!   that fails has two `failed` events, and only the second says why: on the socket the
//!   reason is lost.
//! * After a request was cancelled with `cancel`, its `cancelled` event may or may not still
//!   come. The reply to `cancel` is the one to go by.
//!
//! # Pairing
//!
//! The daemon is BlueZ's pairing agent, the only one it has. A pairing is carried by these
//! messages:
//!
//! | Message | What it carries |
//! |---|---|
//! | `bluetooth.device.operation` with [`Pair`](params::DeviceOperation::Pair) | This side begins. The stages go to its own caller only. |
//! | stream `pairing.request`, [`PairingEvent`](requests::PairingEvent) | The prompts, whichever side began: `requested` and `display`, then `answered` or `cancelled`. |
//! | `bluetooth.requests.snapshot`, [`Requests::pairing`](requests::Requests) | The prompts that are open now, for a caller that comes late. |
//! | `bluetooth.pairing.respond` | The answer. |
//!
//! **A prompt has no owner today.** It names a device, and not the operation it belongs to
//! nor who began that:
//!
//! * Every subscriber of `pairing.request` gets every prompt, with the PIN or number in it,
//!   and so does everybody who asks for `requests.snapshot`.
//! * Everybody may answer, also who did not subscribe. The first answer counts. The second
//!   caller is refused with `pairing-response-rejected`, "pairing request is no longer
//!   pending"; it cannot tell from this whether the other accepted.
//! * All subscribers get `answered` with the reason `accepted` or `rejected`, and nothing in
//!   it says who answered. A prompt that a second window still shows is to be closed at this
//!   event, and at `cancelled`.
//! * A `display` has nothing to answer. When BlueZ asks the next question or shows the next
//!   number, the daemon ends the display before it with `cancelled`.
//! * If nobody subscribed, the prompt waits for its 60 seconds and ends as `timeout`. The
//!   daemon does not refuse it earlier.
//!
//! So with the panel of the new shell and the QML shell on the same daemon, both show each
//! prompt and either may answer. One owner needs a new message; it is not one of these.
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
//! * An optional parameter. An older daemon passes over most that it does not know, so a
//!   caller must not depend on the effect. `adapter.update`, `management.update` and
//!   `device.policy.update` refuse all of their settings when one is unknown.
//! * A method. An older daemon answers `unsupported-method`.
//! * A stream. An older daemon refuses the **whole** subscription with
//!   `unsupported-stream`; ask again without it.
//! * An event of a stream, an operation, a stage, an error code. These are strings, and
//!   readers let unknown ones pass: [`events::Event::parse`] gives `None`,
//!   [`replies::ErrorCode::parse`] too.
//!
//! **With a new version** goes everything else: a field that is renamed, removed, of
//! another type or null where it was not; a parameter that becomes required; and another
//! value of an enum in [`model`], [`audio`] or [`replies`], because an older caller cannot
//! read the whole reply then. The version is one number for all daemons,
//! `shelllist_daemon_core::CONTRACT_VERSION`. It is not negotiated: a caller refuses
//! another version, and all parts are updated together.
//!
//! # The order of the keys
//!
//! On the wire the keys of every object are sorted, because a [`serde_json::Value`]
//! sorts them. GPUI turns on the feature `preserve_order`, which stops that, and Cargo
//! gives it to every package in the same call. So this crate sorts by itself:
//!
//! * Replies, refusals and events are sorted when they are made ([`replies::success`],
//!   [`replies::refused`], [`events::Event::into_value`]), and so is the [`registry`].
//! * Requests are written key by key in a fixed order. Parameters are in the order their
//!   type declares, and the daemon accepts any.
//!
//! `serde_json::to_string` of a type from here is **not** what is sent: it has the fields
//! in the order they are declared.

pub mod audio;
pub mod events;
pub mod fixtures;
pub mod methods;
pub mod model;
pub mod params;
mod registry;
pub mod replies;
pub mod requests;

pub use methods::METHODS;
pub use registry::registry;
pub use shelllist_daemon_core::{
    ApiError, Call, CallTo, ClientMessage, ClientRequest, ClientRoute, RouteKind, ServerMessage,
    Target, WireError, read_body, read_result,
};

use shelllist_daemon_core::{ApiIdentity, DaemonEndpoint};

pub const NAME: &str = "bt-api";
pub const VERSION: u8 = shelllist_daemon_core::CONTRACT_VERSION as u8;
pub const API: ApiIdentity = ApiIdentity::new(NAME, VERSION as u32);

/// The socket is `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "bt-daemon";
/// The same messages go over D-Bus.
pub const BUS_NAME: &str = "org.laufan.BluetoothDaemon";
pub const OBJECT_PATH: &str = "/org/laufan/BluetoothDaemon";
pub const INTERFACE: &str = "org.laufan.BluetoothDaemon2";
pub const ENDPOINT: DaemonEndpoint =
    DaemonEndpoint::new("bt-daemon", BUS_NAME, OBJECT_PATH, INTERFACE);

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct BtDaemon;

impl Target for BtDaemon {
    const API: ApiIdentity = API;
    const SOCKET: &'static str = SOCKET;
}

/// So many operations that ended are remembered, and for so long.
pub const MAX_ENDED_OPERATIONS: usize = 64;
pub const OPERATION_RETENTION_SECONDS: u64 = 300;

pub mod stream {
    /// The whole state: radio, adapters, devices, policies.
    pub const CHANGED: &str = "bluetooth.changed";
    /// The prompts of pairings, to every subscriber.
    pub const PAIRING: &str = "pairing.request";
    /// Operations on devices, each to its own caller.
    pub const OPERATION: &str = "bluetooth.operation";
    pub const SCAN: &str = "bluetooth.scan";
    /// Files that are sent or come in.
    pub const OBEX: &str = "bluetooth.obex.transfer";
    /// The sound of the devices.
    pub const AUDIO: &str = "bluetooth.audio.changed";
}

pub const STREAMS: &[&str] = &[
    stream::CHANGED,
    stream::PAIRING,
    stream::OPERATION,
    stream::SCAN,
    stream::OBEX,
    stream::AUDIO,
];
