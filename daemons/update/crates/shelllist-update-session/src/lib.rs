//! Session-side update domain. Privileged work is never run here: the only
//! effects are validated by the wheel-only system action socket (see `actions`).
pub mod actions;
pub mod api;
pub mod notification;
pub mod state;
pub mod updates;
mod worker;
pub mod model {
    pub use shelllist_update_status::api::{UpdateJob, UpdateLane, UpdateState};
}
pub mod time {
    pub fn unix_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX)
    }
}

pub mod client;
pub mod service;
