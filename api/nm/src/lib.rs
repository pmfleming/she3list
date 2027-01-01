//! The messages of the network daemon's socket, `$XDG_RUNTIME_DIR/nm-daemon.sock`.
//!
//! Every request, reply and event is a type here. The daemon writes them and its
//! callers read them, so what one side changes the other does not compile without.
//! The crate only describes: it has no runtime, opens nothing, and knows nothing of
//! NetworkManager. Paths of its objects are text with a checked form,
//! [`model::NmObjectPath`].
//!
//! | On the wire | Here |
//! |---|---|
//! | A call and its parameters | the unit structs of [`methods`], with [`params`] |
//! | A reply | [`replies`], with [`model`] |
//! | A refusal | [`refusal`] |
//! | An event | [`events::Event`], with a type for each stream |
//! | What each method and stream is for | [`registry`] |
//! | A line around these | [`ClientMessage`] and [`ServerMessage`], the same for all daemons |
//!
//! # Calling
//!
//! ```
//! use nm_api::{API, ClientMessage, ServerMessage, methods::RadioSetAirplaneMode, read_result};
//! use nm_api::params::SetEnabledParams;
//!
//! let request =
//!     ClientMessage::call::<RadioSetAirplaneMode>("1", &SetEnabledParams { enabled: true }, None)?;
//! assert_eq!(
//!     serde_json::to_string(&request)?,
//!     r#"{"id":"1","method":"radio.setAirplaneMode","op":"call","params":{"enabled":true}}"#
//! );
//!
//! let line = r#"{"id":"1","kind":"response","ok":true,"response":
//!     {"protocol":"nm-api","version":2,"ok":true,"data":{"result":{
//!         "message":"Airplane mode enabled","radios":{"airplane_mode":true,
//!             "wireless_available":true,"wireless_enabled":false,
//!             "wireless_hardware_enabled":true,"wwan_available":true,
//!             "wwan_enabled":false,"wwan_hardware_enabled":true}}}}}"#;
//! if let ServerMessage::Response { result: Ok(reply), .. } = ServerMessage::parse(line)? {
//!     assert!(read_result::<RadioSetAirplaneMode>(API, reply.get())?.radios.airplane_mode);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A method that takes time replies [`replies::Started`] at once, and its events have the
//! same `request_id`. They go only to a connection that **subscribed to the stream before**;
//! `operation.status` says where the operation is for one that did not. An operation belongs
//! to the connection that started it: when that ends, the operation is cancelled.
//!
//! A subscription begins with an event `subscribed`, and for a stream that brings a state
//! with that state. [`events::NetworksDelta`] says what to do after a lost event.
//!
//! No message is large. A list of networks is the largest, with some kilobytes for each
//! network, and a request has at most 1 MiB.
//!
//! # Cancelling
//!
//! `cancel` on the socket ends an operation or a subscription by its id. The caller hears
//! three things, and a socket caller not all of them:
//!
//! * The reply, [`replies::Cancelled`], or the refusal `request-not-found`.
//! * An event `cancelled` of `daemon.request` or `daemon.subscription`, streams that nobody
//!   subscribes to, with [`events::CancellationEvent`].
//! * The last event `cancelled` of the operation itself. **Over the socket it does not come**
//!   when the caller cancelled: the reply has ended the id for this connection. It comes over
//!   D-Bus, and to both when the daemon ended the operation, for example at its time limit.
//!
//! So a caller treats a good reply as the end. What the operation had begun is undone after it.
//!
//! # Prompts for secrets
//!
//! NetworkManager asks this daemon when a connection needs a secret that it does not have. The
//! daemon asks on, and these messages carry it:
//!
//! | Message | From | What |
//! |---|---|---|
//! | [`events::SecretEvent::Requested`] on `wifi.secret` | daemon | what to ask ([`events::SecretPrompt`]), and how long there is |
//! | `wifi.secret.provide` with [`params::SecretProvideParams`] | caller | the answer, or `cancel` |
//! | [`replies::SecretProvided`] | daemon | whether anybody waited for that answer |
//! | [`events::SecretEvent::Delivered`], [`Persistence`](events::SecretEvent::Persistence) | daemon | NetworkManager has it, and has saved it or not |
//! | [`events::SecretEvent::Cancelled`] | daemon | close the prompt |
//!
//! Subscribing to `wifi.secret` is what makes a caller one that can ask. **A prompt has no
//! single owner today:**
//!
//! * It goes to every connection that is subscribed at that moment, and each of them may
//!   answer. With two panels a person sees two prompts.
//! * The first answer counts. A second caller gets a good reply with `accepted: false` and
//!   the status `unavailable`, the same as for a prompt that expired or never was.
//! * Nobody is told that another took the prompt. The others learn it from the events that
//!   follow (`delivered`, `persistence` or `cancelled`), which all of them get, so they must
//!   close the prompt on each of these.
//! * Who subscribes while a prompt is open does not get it, and cannot answer it. That is
//!   also a panel that starts again: the prompt waits for nobody until its time is over.
//! * Without any subscriber NetworkManager gets "no secrets" at once and the connect fails.
//! * When NetworkManager asks again for the same setting of the same profile, the older
//!   prompt is `cancelled`, without a reason.
//! * An answer with a choice of `save` that the profile does not allow is **refused**, with
//!   `reason` and `delivered: false` in the details. The prompt stays open.
//!
//! There is a second way to ask, before NetworkManager is involved: a network says in
//! [`model::NetworkEntry::connect_prompt`] what `wifi.connectTarget` needs, a hidden one in
//! [`model::WifiStatus`], and a connect that failed in `recovery_prompt`. Those belong to
//! the caller that connects; no other hears of them.
//!
//! # Where secrets travel
//!
//! | To the daemon | |
//! |---|---|
//! | [`params::ConnectTargetParams`] | `password`, and those of [`model::EnterpriseAuth`], in `enterprise` or in the target |
//! | [`params::SecretProvideParams`] | `password`, `values` |
//! | [`params::HotspotStartParams`] | `passphrase` |
//! | the update of `wifi.profile.operation` | `password`, `secrets` |
//! | `wifi.qr.parse`, `wifi.qr.render`, `wifi.qr.connect` | `payload`, the text of a code with the passphrase in it |
//!
//! | To the caller | |
//! |---|---|
//! | `wifi.profile.operation` with `secret` | `password`, `values` |
//! | the same with `share`, `wifi.qr.render` | `password`, and the code as text and as picture |
//! | `hotspot.start`, its event `succeeded`, `hotspot.status` | `passphrase`, and the code to join |
//!
//! These types have no `Display`, and either no `Debug` or one that prints only their name.
//! The parameters are not in the text of a request that is printed either. Nothing clears
//! them from memory after use.
//!
//! **No refusal repeats a secret.** An error of `serde_json` quotes the value that it could not
//! use. These types are read so that theirs names the field, the kind of what was sent and
//! what was expected:
//!
//! ```text
//! `enterprise`: `pin`: invalid type: integer, expected a string at line 3 column 13
//! ```
//!
//! That is so for every field that the type does not name as an open one, for a text or a
//! number in the place of the whole object, and for each item of a list. The name of a field
//! that the type does not have is not repeated either. What is known to be no
//! secret is open and still quoted, such as the `channel` of a hotspot. The login of a company
//! network with the paths of its keys, the hardware address, the host name and the users of a
//! profile are no secrets, but they are closed too: a refusal may end in a report of a bug. A caller that cannot
//! read a reply with a secret gets such an error too. A new type with a secret goes into
//! `quiet!`, in `src/quiet.rs`. A program that reads a secret as a type of its own does it with
//! [`read_quietly`].
//!
//! # Changing a message
//!
//! The other side may be older: the QML shell reads the same socket, and a daemon can
//! run on after its caller was updated.
//!
//! **Without a new version**, a message may get more:
//!
//! * A field of a reply or an event. Readers ignore fields they do not know. The type gives it
//!   `#[serde(default)]`, for replies of an older daemon.
//! * A method. An older daemon answers `unsupported-method`.
//! * A stream. An older daemon refuses the **whole** subscription; ask again without it.
//! * An event of a stream: [`events::Event::parse`] gives `None` for one it does not know.
//! * An optional parameter. **An older daemon refuses it**, because the types of parameters
//!   have `deny_unknown_fields`; send it only when it is needed.
//!
//! The name of a type of parameters, the number of its fields and their order are in the
//! refusals, see [`params`].
//!
//! **With a new version** goes everything else: a field that is renamed, removed or of
//! another type, a parameter that becomes required, and a new word where the type here is an
//! `enum` without `Other`, because an older caller cannot read the message then. The version is
//! one number for all daemons, `shelllist_daemon_core::CONTRACT_VERSION`. It is not negotiated.
//!
//! `test_support/wire-v2.txt` ([`fixtures::FROZEN_TEXT`]) has the text of every message, as the
//! daemon sent it before these types were made. It is changed by hand and on purpose, never
//! to make a test pass.
//!
//! # The order of the keys
//!
//! On the wire the keys of every object are sorted. A [`serde_json::Value`] does that, but
//! not with the feature `preserve_order`, which GPUI turns on and Cargo then gives to every
//! package in the same call. So this crate sorts by itself: replies and refusals in
//! [`replies::success`] and [`refusal`], events in [`events::Event::into_value`].
//! `serde_json::to_string` of a type from here is **not** what is sent: it has the fields in
//! the order they are declared.

pub mod events;
pub mod fixtures;
pub mod methods;
pub mod model;
pub mod params;
mod quiet;
pub mod refusal;
pub mod registry;
pub mod replies;
mod words;

pub use methods::METHODS;
pub use quiet::read_quietly;
pub use shelllist_daemon_core::{
    ApiError, Call, CallTo, ClientMessage, ClientRequest, ClientRoute, RouteKind, ServerMessage,
    Target, WireError, read_body, read_result,
};

use shelllist_daemon_core::{ApiIdentity, DaemonEndpoint};

pub const NAME: &str = "nm-api";
pub const VERSION: u32 = shelllist_daemon_core::CONTRACT_VERSION;
pub const API: ApiIdentity = ApiIdentity::new(NAME, VERSION);

/// The socket is `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
pub const SOCKET: &str = "nm-daemon";
/// The same messages go over D-Bus, on the session bus.
pub const BUS_NAME: &str = "org.laufan.NmDaemon";
pub const OBJECT_PATH: &str = "/org/laufan/NmDaemon";
pub const INTERFACE: &str = "org.laufan.NmDaemon2";
pub const ENDPOINT: DaemonEndpoint = DaemonEndpoint::new(SOCKET, BUS_NAME, OBJECT_PATH, INTERFACE);

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct NmDaemon;

impl Target for NmDaemon {
    const API: ApiIdentity = API;
    const SOCKET: &'static str = SOCKET;
}
