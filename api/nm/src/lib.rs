//! The messages of the network daemon's socket, `$XDG_RUNTIME_DIR/nm-daemon.sock`.
//!
//! Every request, answer and event is a type here. The daemon writes them and its callers
//! read them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of how the daemon works.
//! Paths of NetworkManager's objects are text with a checked form, [`model::NmObjectPath`].
//!
//! | On the socket | Here |
//! |---|---|
//! | A method, a stream | the unit structs of [`wifi`], [`network`] and [`operations`] |
//! | Parameters | [`params`] |
//! | Results | [`replies`], with [`model`] |
//! | States | [`events`], and which of two is newer: [`clock`] |
//! | What a method refuses, and why an operation failed | [`refusals`] |
//! | Everything around these | [`shelllist_daemon_core::socket`], the same for all daemons |
//!
//! # Calling
//!
//! The shell has `client::FrameClient`, and a program without a runtime has
//! [`BlockingCaller`](shelllist_daemon_core::BlockingCaller):
//!
//! ```no_run
//! use std::{ops::ControlFlow, path::Path, time::Duration};
//! use nm_api::{NmDaemon, events::ScanProgress, params::ScanParams};
//! use nm_api::{network::Connectivity, wifi::Scan};
//! use shelllist_daemon_core::BlockingCaller;
//!
//! let long = Duration::from_secs(40);
//! let mut daemon = BlockingCaller::connect(NmDaemon, Path::new("/run/user/1000/nm-daemon.sock"), long)?;
//! println!("{}", daemon.call::<Connectivity>(&(), long).unwrap().state);
//! let (begun, rest) = daemon.call_then::<Scan>(&ScanParams::default(), long).unwrap();
//! println!("{} runs", begun.request_id);
//! rest.watch(|event| {
//!     println!("{event:?}");
//!     ControlFlow::Continue(())
//! })
//! .unwrap();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Operations
//!
//! What takes long answers [`replies::Started`] at once, and then its stream follows: every
//! state of it, to its end. Nothing has to be watched before, and nothing can be missed: a
//! reader that is too slow gets the state that holds then. Another connection cannot watch it.
//!
//! An operation belongs to the connection that began it. When that ends, the operation is
//! cancelled. To stop watching does not end it; `operation.cancel` does. What it had begun is
//! undone, and the last state says `Cancelled`. That also comes when the daemon ends the
//! operation itself, for example at its time limit. A connect whose NetworkManager went away
//! was cancelled by nobody, and ends with [`events::ConnectStep::Lost`].
//!
//! **An answer that got lost does not say that nothing happened.** Before a connect is begun
//! again, `operation.status` has to have said how the last one ended.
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
//! Watching `wifi.secret` is what makes a caller one that can ask. **A prompt has no single
//! owner:**
//!
//! * It goes to every connection that watches at that moment, and each of them may answer.
//!   With two panels a person sees two prompts.
//! * The first answer counts. A second caller gets a good result with `accepted: false` and
//!   the status `Unavailable`, the same as for a prompt that expired or never was.
//! * Nobody is told that another took the prompt. Everyone who was asked gets the event that
//!   closes it, exactly once, and it is either `Delivered` or `Cancelled`. A prompt that one
//!   person refuses is `Cancelled` for all, and so is one whose answer was of no use.
//! * Who begins to watch while a prompt is open does not get it, and cannot answer it. That
//!   is also a panel that starts again: the prompt waits for nobody until its time is over.
//! * Without anybody who watches, NetworkManager gets "no secrets" at once and the connect
//!   fails.
//! * When NetworkManager asks again for the same setting of the same profile, the older
//!   prompt is `Cancelled`, without a reason.
//! * An answer that cannot be handed on is refused with [`refusals::NotDelivered`]: its `save`
//!   is one that the profile does not allow, or it is empty or not whole. Only its sender
//!   hears that, and the prompt stays open for all.
//!
//! There is a second way to ask, before NetworkManager is involved: a network says in
//! [`model::NetworkEntry::connect_prompt`] what `wifi.connectTarget` needs, a hidden one in
//! [`model::WifiStatus`], and a connect that failed in
//! [`recovery_prompt`](events::ConnectFailed::recovery_prompt). Those belong to the caller
//! that connects; no other hears of them.
//!
//! # Where secrets travel
//!
//! | To the daemon | |
//! |---|---|
//! | [`params::ConnectTargetParams`] | `password`, `private_key_password`, `pin` |
//! | [`params::SecretProvideParams`] | `password`, `values` |
//! | [`params::HotspotStartParams`] | `passphrase` |
//! | the update of `wifi.profile.operation` | `password`, `secrets` |
//! | `wifi.qr.parse`, `wifi.qr.render`, `wifi.qr.connect` | `payload`, the text of a code with the passphrase in it |
//!
//! | To the caller | |
//! |---|---|
//! | `wifi.profile.operation` with `RevealSecret` | `values` |
//! | the same with `Share`, and `wifi.qr.render` | `password`, and the code as text and as picture |
//! | the end of `hotspot.start` | `passphrase`, and the code to join |
//!
//! Each is a [`Secret`](shelllist_daemon_core::socket::Secret): it prints only its size, and
//! its memory is wiped. No refusal and no line of the log has one. The login of a company
//! network, the hardware addresses and the users of a profile are no secrets, but their types
//! print nothing of them either, because a log may end in a report of a bug.
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers. What may not be in a type is said by the tests that the
//! declarations write.
//!
//! The daemon also stores some of these types as JSON, in files of its own. A change of a name
//! there is a change of its state: [`replies::PortalIntent`] with its [`params::PortalMode`] and
//! [`params::PortalOutcome`] in the ledger of sign-in pages, and [`model::NetworkEntry`] and
//! [`model::WifiStatus`] in the cache. The words of a `words!` type are those of the files, too.

use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity, api::Daemon, socket::Opening,
};

pub mod clock;
pub mod events;
pub mod examples;
pub mod model;
pub mod network;
pub mod operations;
pub mod params;
pub mod refusals;
pub mod replies;
pub mod wifi;
mod words;

shelllist_daemon_core::on_socket! {
    tables: [wifi, network, operations];
    sources: ["src"];
}

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct NmDaemon;

impl Daemon for NmDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "nm-daemon";
}

const DOMAIN: &str = "network";
/// Its answer can be thrown away when the caller goes.
const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, DOMAIN);
/// It waits for NetworkManager, which may take longer than a reading.
const EFFECT: MethodPolicy = MethodPolicy {
    ack_budget_ms: 60_000,
    ..MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, DOMAIN)
};
/// It answers when it has begun.
const OPERATION: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, DOMAIN);
