//! The messages of the Bluetooth daemon's socket, `$XDG_RUNTIME_DIR/bt-daemon.sock`.
//!
//! Every request, answer and event is a type here. The daemon writes them and its callers
//! read them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of BlueZ.
//!
//! | On the socket | Here |
//! |---|---|
//! | A method, a stream | the unit structs of [`bluetooth`] |
//! | Parameters | [`params`] |
//! | Results and states | [`model`], [`audio`] and [`requests`] |
//! | What only one method refuses, and why something failed | [`refusals`] |
//! | Everything around these | [`shelllist_daemon_core::socket`], the same for all daemons |
//!
//! # Calling
//!
//! The shell has `client::FrameClient`, and a program without a runtime has
//! [`BlockingCaller`](shelllist_daemon_core::BlockingCaller):
//!
//! ```no_run
//! use std::{ops::ControlFlow, path::Path, time::Duration};
//! use bt_api::{BtDaemon, bluetooth::{GetSnapshot, OperateDevice}, model::Seen};
//! use bt_api::params::{DeviceOperation, DeviceOperationParams};
//! use shelllist_daemon_core::BlockingCaller;
//!
//! let long = Duration::from_secs(5);
//! let mut daemon = BlockingCaller::connect(BtDaemon, Path::new("/run/user/1000/bt-daemon.sock"), long)?;
//! let Seen::There(now) = daemon.call::<GetSnapshot>(&(), long).unwrap().seen else {
//!     return Ok(());
//! };
//! // The policy of the device decides what is left out here.
//! let connect = DeviceOperationParams {
//!     key: now.devices[0].key.clone(),
//!     operation: DeviceOperation::CONNECT,
//! };
//! let (begun, rest) = daemon.call_then::<OperateDevice>(&connect, long).unwrap();
//! println!("{} is {:?}", begun.request_id, begun.stage);
//! rest.watch(|event| {
//!     println!("{event:?}");
//!     ControlFlow::Continue(())
//! })
//! .unwrap();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Following a request
//!
//! An operation on a device, a search and a file that is sent are answered as soon as they
//! are begun. What becomes of them comes after the answer, to the end.
//!
//! They belong to the connection that began them. Only there can they be stopped, by a method
//! of their own, and **when that connection ends, they end**. To stop watching them stops
//! nothing. Nobody owns a file that comes in: everybody may answer and stop it.
//!
//! Something that was told to BlueZ is never told again by itself, and never undone.
//!
//! # Pairing
//!
//! The daemon is BlueZ's pairing agent, the only one it has. A pairing is carried by these
//! messages:
//!
//! | Message | What it carries |
//! |---|---|
//! | [`OperateDevice`](bluetooth::OperateDevice) with [`Pair`](params::DeviceOperation::Pair) | This side begins. The stages go to its own caller only. |
//! | the stream [`PairingPrompts`](bluetooth::PairingPrompts) | The prompts that are open now, whichever side began, and how the last ones ended. |
//! | [`AnswerPairing`](bluetooth::AnswerPairing) | The answer. |
//!
//! **A prompt has no owner.** It names a device, and not the operation it belongs to nor who
//! began that:
//!
//! * Everybody who watches gets every prompt, with the PIN or number in it, and so does
//!   everybody who asks for [`GetRequests`](bluetooth::GetRequests).
//! * Everybody may answer, also who does not watch. The first answer counts. The second caller
//!   hears that the prompt is not known; the list says how it ended, and not who answered.
//! * A prompt that only shows something has nothing to answer. When BlueZ asks the next
//!   question or shows the next number, the one before it ends.
//! * If nobody watches, the prompt waits for its 60 seconds and ends as
//!   [`TimedOut`](requests::PromptEnd::TimedOut). The daemon does not refuse it earlier.
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers. What may not be in a type is said by the tests that the
//! declaration writes.
//!
//! The daemon also stores some of these types as JSON, and must go on reading them. A change
//! of a name there is a change of its state: [`model::ManagementPolicy`] with
//! [`model::LaunchState`], [`model::AudioRoute`] and [`model::Battery`].

pub mod audio;
pub mod bluetooth;
pub mod examples;
pub mod model;
pub mod params;
pub mod refusals;
pub mod requests;

use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [bluetooth];
    sources: ["src"];
}

/// So many operations that ended are remembered, and for so long.
pub const MAX_ENDED_OPERATIONS: usize = 64;
pub const OPERATION_RETENTION_SECONDS: u64 = 300;

/// The longest key of a device, an adapter, a profile or an endpoint. Those of the daemon are
/// much shorter.
pub const MOST_KEY_BYTES: usize = 128;
/// The longest name that Bluetooth has.
pub const MOST_NAME_BYTES: usize = 248;

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct BtDaemon;

impl Daemon for BtDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "bt-daemon";
}
