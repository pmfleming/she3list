//! The messages of the app daemon's socket, `$XDG_RUNTIME_DIR/app-daemon.sock`.
//!
//! Every request, answer and event is a type here. The daemon writes them and its callers
//! read them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of how the daemon works.
//!
//! | On the socket | Here |
//! |---|---|
//! | A method, a stream | the unit structs of [`applications`] |
//! | Parameters | [`params`] |
//! | Results and states | [`model`], [`projection`] and [`software`] |
//! | What only one method refuses | [`refusals`] |
//! | Whether the daemon can keep its data | [`kept`], around [`persistence`], which is the same for all daemons |
//! | Everything around these | [`shelllist_daemon_core::socket`], the same for all daemons |
//!
//! # Calling
//!
//! The shell has `client::FrameClient`, and a program without a runtime has
//! [`BlockingCaller`](shelllist_daemon_core::BlockingCaller):
//!
//! ```no_run
//! use std::{ops::ControlFlow, path::Path, time::Duration};
//! use app_api::{AppDaemon, applications::{Execute, Query}};
//! use app_api::params::{ApplicationAction, ExecuteParams, QueryParams};
//! use shelllist_daemon_core::BlockingCaller;
//!
//! let long = Duration::from_secs(5);
//! let mut daemon = BlockingCaller::connect(AppDaemon, Path::new("/run/user/1000/app-daemon.sock"), long)?;
//! let page = daemon.call::<Query>(&QueryParams::default(), long).unwrap();
//! let first = &page.applications[0].identity.id;
//! let (accepted, rest) = daemon
//!     .call_then::<Execute>(&ExecuteParams::of(first, ApplicationAction::Launch), long)
//!     .unwrap();
//! println!("{} is {:?}", accepted.id, accepted.status);
//! rest.watch(|event| {
//!     println!("{event:?}");
//!     ControlFlow::Continue(())
//! })
//! .unwrap();
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers. What may not be in a type is said by the tests that the
//! declaration writes.
//!
//! The daemon also stores some of these types as JSON, and must go on reading them. A change
//! of a name there is a change of its state, see `daemons/app/src/history/payload.rs`:
//! [`model::ComputeUsage`], [`model::StorageUsage`], [`model::NetworkUsage`],
//! [`model::ResourcePeaks`] and [`model::ResourceAvailability`].

pub mod applications;
pub mod examples;
pub mod kept;
pub mod model;
pub mod params;
pub mod projection;
pub mod refusals;
pub mod software;

pub use shelllist_daemon_core::persistence;
use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [applications];
    sources: ["src"];
}

/// The name of the usage history in [`persistence::Persistence::parts`].
pub const PERSISTENCE_HISTORY: &str = "history";

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct AppDaemon;

impl Daemon for AppDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "app-daemon";
}
