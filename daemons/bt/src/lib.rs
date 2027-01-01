//! Bluetooth policy service with a versioned JSON API and session D-Bus transport.
//!
//! [`run`] is the whole daemon; `main.rs` is the program around it. `bt-rssi-helper` is
//! another program, in a process of its own: it alone holds a capability
//! (`CAP_NET_ADMIN`), runs as a user of its own on the system bus, and gives the daemon
//! nothing but the signal strength of a connected device.
//!
//! Backends expose testable operations independently of the service transport.
//! Hardware operations require BlueZ/PipeWire; protocol metadata is available offline.
#![recursion_limit = "256"]
/// The answers to requests of the backend.
pub mod api;
/// PipeWire Bluetooth profiles, endpoints and change monitoring.
pub mod audio;
/// Injectable Bluetooth operations and typed failure classification.
pub mod backend;
/// BlueZ access, monitoring, identity and recovery integration.
pub mod bluez;
/// Frontend-owned JSON Lines bridge to the session service.
pub mod client;
mod config;
/// Session D-Bus service, request ownership and subscriptions.
pub mod daemon;
mod fast_pair;
mod framing;
#[cfg(test)]
mod frontend_contract;
mod identity;
/// What the log does not say: whose device it is.
pub mod log;
mod maestro;
mod management;
mod obex;
/// Pairing-agent prompts, responses and cancellation.
pub mod pairing;
mod presentation;
mod rfkill;
/// Capability-scoped connected-link RSSI broker; deployed as a separate service.
pub mod rssi_helper;
mod sony;
mod state;
mod task;
#[cfg(test)]
mod test_bus;
mod time;
mod vendor_channel;

pub use config::Config;
pub use daemon::run;
pub use rfkill::RadioSwitch;
