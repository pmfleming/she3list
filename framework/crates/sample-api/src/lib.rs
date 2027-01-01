//! The messages of a daemon that does not exist: a lamp, and a safe with a passphrase.
//!
//! It shows all that an api crate on the socket has, and it is how the framework tests the
//! macros in a crate of their own. Nobody ships it. Copy the `Cargo.toml`, `build.rs`, and the
//! two parts below.

pub mod lamp;
pub mod safe;

use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [lamp, safe];
    sources: ["src"];
}

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct SampleDaemon;

impl Daemon for SampleDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "sample-daemon";
}
