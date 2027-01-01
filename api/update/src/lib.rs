//! The messages of the update daemon, as types: of its socket
//! `$XDG_RUNTIME_DIR/update-daemon.sock`, and of what it asks the update worker.
//!
//! Every request, answer and event is a type here. One side writes them and the other reads
//! them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of how an update works.
//!
//! | On a socket | Here |
//! |---|---|
//! | What the session can ask the daemon | the unit structs of [`session`] |
//! | What the daemon asks the worker, which reads for it | the unit structs of [`reader`] |
//! | Parameters | [`params`] |
//! | Results and states | [`overview`], [`history`], [`generations`], [`software`], [`pending`], [`runs`] |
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
//! use shelllist_daemon_core::BlockingCaller;
//! use update_api::{UpdateDaemon, overview::Reported, session::Overview};
//!
//! let long = Duration::from_secs(6);
//! let mut daemon = BlockingCaller::connect(UpdateDaemon, Path::new("/run/user/1000/update-daemon.sock"), long)?;
//! let overview = daemon.call::<Overview>(&(), long).unwrap();
//! match overview.report {
//!     Reported::Known(report) => println!("looked at {}", report.observed_at),
//!     Reported::Unknown { why } => println!("nobody knows: {why}"),
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Who decides
//!
//! Nothing here allows anything. What is shown can be old, so the worker looks at everything
//! again before it changes the system, and root asks who wants it.
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers.
//!
//! The worker also stores some of these types as JSON, and must go on reading them:
//! [`runs::RunRecord`], [`pending::PendingSet`], [`pending::Attempt`] and
//! [`software::Policy`].

pub mod examples;
pub mod generations;
pub mod history;
pub mod overview;
pub mod params;
pub mod pending;
pub mod reader;
pub mod refusals;
pub mod runs;
pub mod session;
pub mod software;

use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [session, reader];
    sources: ["src"];
}

/// The daemon of the session, as a type: a connection to it takes its own methods and no
/// others.
#[derive(Debug, Clone, Copy)]
pub struct UpdateDaemon;

impl Daemon for UpdateDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "update-daemon";
}

/// The update worker when it reads for somebody: `update-worker read`, with the connection
/// as its standard input. It is started for one connection, and belongs to whoever started
/// it. No socket has its name.
#[derive(Debug, Clone, Copy)]
pub struct UpdateReader;

impl Daemon for UpdateReader {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "update-reader";
}
