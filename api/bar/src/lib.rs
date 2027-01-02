//! The messages of the sockets of the five daemons of the bar: `bar-daemon`,
//! `notification-daemon`, `power-daemon`, `compositor-daemon` and `activity-daemon`.
//!
//! Every request, answer and event is a type here. The daemons write them and their callers read
//! them, so what one side changes the other does not compile without. The crate only describes:
//! it has no runtime, opens nothing, and knows nothing of how the daemons work.
//!
//! | Daemon | As a type | Its messages |
//! |---|---|---|
//! | `bar-daemon` | [`BarDaemon`] | [`status`]: media, sound, brightness, colours, search |
//! | `notification-daemon` | [`NotificationDaemon`] | [`notifications`]: what is shown, history, center |
//! | `power-daemon` | [`PowerDaemon`] | [`power`]: batteries, power profile, sleep |
//! | `compositor-daemon` | [`CompositorDaemon`] | [`compositor`]: workspaces, work area, displays |
//! | `activity-daemon` | [`ActivityDaemon`] | [`activity`]: calendar, agenda, places, time zone |
//!
//! Each listens at `<its name>.sock` in `$XDG_RUNTIME_DIR`, and a connection to one takes only
//! what that one answers. What is around these messages is
//! [`shelllist_daemon_core::socket`], the same for all daemons.
//!
//! # Calling
//!
//! The shell has `client::FrameClient`, and a program without a runtime has
//! [`BlockingCaller`](shelllist_daemon_core::BlockingCaller):
//!
//! ```no_run
//! use std::{path::Path, time::Duration};
//! use bar_api::{BarDaemon, status::media::{Action, Operate, Operation}};
//! use shelllist_daemon_core::BlockingCaller;
//!
//! let long = Duration::from_secs(5);
//! let socket = Path::new("/run/user/1000/bar-daemon.sock");
//! let mut daemon = BlockingCaller::connect(BarDaemon, socket, long)?;
//! let pause = Operation { player_id: None, action: Action::PlayPause };
//! match daemon.call::<Operate>(&pause, long) {
//!     Ok(done) => println!("{} did it", done.player_id),
//!     Err(why) => println!("nobody did it: {why}"),
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # State
//!
//! Every stream tells the whole state of its subject, and a watch begins with it, so a caller
//! that watches asks for no snapshot. As a snapshot and an event can overtake one another, a
//! state is [`Published`](published::Published) with its number. What a method answers has no
//! number and is never newer than what the stream tells.
//!
//! Take every state as all there is, and never work out what changed from two of them. What a
//! caller that is slower than the changes hears:
//!
//! - **Most streams tell only the newest state.** A state between is left out, and nobody says so:
//!   a gap in the numbers is no loss, because the state after it is whole.
//! - **Three streams tell every step**, because the steps themselves are shown:
//!   [`BatteryChanged`](power::battery::BatteryChanged),
//!   [`PowerSleepChanged`](power::sleep::PowerSleepChanged) and
//!   [`HardwareChanged`](status::HardwareChanged). There a step is left out only with
//!   [`Missed`](shelllist_daemon_core::socket::Event::Missed), and only when a caller is more than
//!   128 steps behind.
//! - **Any stream says `Missed`** when a caller has too much unread. The whole state as it is now
//!   comes next, so there is nothing to ask for.
//!
//! # Changing a message
//!
//! Change the type. The daemons and their callers are always one build, and two builds that meet
//! turn each other away at the opening, so there is no version to raise and nothing to keep for
//! older callers. What may not be in a type is said by the tests that the declaration writes.
//!
//! The daemons also keep some of these types in their files, and must go on reading them. Where
//! a type is one of those, it says so, and `tests/meaning.rs` has what an older daemon wrote.
//!
//! Every daemon has a module `examples` with made-up messages in which everything optional is
//! present, for the tests of both sides.

pub mod activity;
pub mod compositor;
pub mod notifications;
pub mod power;
pub mod published;
pub mod status;

pub use activity::ActivityDaemon;
pub use compositor::CompositorDaemon;
pub use notifications::NotificationDaemon;
pub use power::PowerDaemon;
pub use status::BarDaemon;

shelllist_daemon_core::on_socket! {
    tables: [
        power, power::battery, power::operations, power::profile, power::sleep,
        activity, activity::agenda, activity::calendar, activity::location,
        notifications, notifications::active, notifications::settings, notifications::history,
        notifications::center,
        compositor, compositor::displays, compositor::workspaces,
        status, status::media, status::audio, status::brightness, status::theme, status::search,
    ];
    sources: ["src"];
}
