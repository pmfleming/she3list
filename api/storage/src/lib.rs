//! The messages of the storage daemon's socket, `$XDG_RUNTIME_DIR/storage-daemon.sock`.
//!
//! Every request and answer is a type here. The daemon writes them and its callers read
//! them, so what one side changes the other does not compile without. The crate only
//! describes: it has no runtime, opens nothing, and knows nothing of how the daemon works.
//!
//! | On the socket | Here |
//! |---|---|
//! | A method | the unit structs of [`storage`] |
//! | Parameters | [`params`], and [`model::Policy`] |
//! | Results | [`model`] |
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
//! use storage_api::{StorageDaemon, storage::{Inventory, State}};
//!
//! let long = Duration::from_secs(5);
//! let socket = Path::new("/run/user/1000/storage-daemon.sock");
//! let mut daemon = BlockingCaller::connect(StorageDaemon, socket, long)?;
//! let state = daemon.call::<State>(&(), long).unwrap();
//! // Large, and only another one when `inventory` of the state is.
//! let inventory = daemon.call::<Inventory>(&(), long).unwrap();
//! println!("{:?}: {:?}", state.work, inventory.map(|it| it.usage.len()));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! There are no streams. Whoever shows storage asks for [`storage::State`] while it is
//! visible. That never looks at more of the disk than its free space.
//!
//! # Changing a message
//!
//! Change the type. The daemon and its callers are always one build, and two builds that
//! meet turn each other away at the opening, so there is no version to raise and nothing to
//! keep for older callers. What may not be in a type is said by the tests that the
//! declaration writes.
//!
//! The daemon also keeps some of these types in its files, as JSON, and reads them again
//! after an update. A change of a name there is a change of its state, see
//! `daemons/storage/src/state.rs`: [`model::Policy`], [`model::Run`], [`model::Usage`],
//! [`model::Candidate`], [`model::Observed`] and [`model::Advisory`], with what is in them.

pub mod examples;
pub mod model;
pub mod params;
pub mod refusals;
pub mod storage;

use shelllist_daemon_core::{api::Daemon, socket::Opening};

shelllist_daemon_core::on_socket! {
    tables: [storage];
    sources: ["src"];
}

/// The daemon as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct StorageDaemon;

impl Daemon for StorageDaemon {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "storage-daemon";
}
