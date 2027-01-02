//! The update daemon of the session: [`run`] is the whole daemon, `bin/update-daemon.rs` the
//! program around it.
//!
//! It runs as the person and never changes the system. What a person asks for goes to the
//! sockets of root, and root looks at everything again.
mod api;
mod config;
mod daemon;
mod logind;
#[expect(
    clippy::disallowed_methods,
    reason = "the bar takes a notification as JSON over D-Bus, until it is on the socket (job 7)"
)]
mod notification;
mod state;
#[cfg(test)]
mod tests;
pub mod updates;
mod worker;

pub use config::{Config, System};
pub use daemon::run;
pub use notification::NotificationService;

mod time {
    pub fn unix_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX)
    }
}
