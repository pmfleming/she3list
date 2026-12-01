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

#[cfg(test)]
pub(crate) mod test_bus {
    use std::ffi::OsStr;
    /// Run one test of this binary as the child of a private session bus. Pure
    /// builds have no host /etc/dbus-1/session.conf, so the bus is isolated
    /// from host configuration and service activation.
    pub(crate) fn run_child(child: &str, env: &[(&str, &OsStr)]) {
        let result = std::process::Command::new("dbus-run-session")
            .arg(concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/test_support/dbus-session.conf"
            ))
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", child, "--nocapture"])
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
