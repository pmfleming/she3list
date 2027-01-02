//! What the tests of the modules share.
use crate::{Config, System};
use std::path::Path;

/// Nothing of it exists but what a test makes in `root`.
pub(crate) fn config(root: &Path) -> Config {
    Config {
        runtime_dir: Some(root.join("run")),
        state_dir: root.join("state"),
        rebuild_dir: None,
        worker: root.join("no-worker"),
        shelllist: root.join("no-shelllist"),
        deliveries: None,
        system: System {
            actions: root.join("actions.sock"),
            policy: root.join("policy.sock"),
            observations: None,
            bus: Some("unix:path=/nonexistent".into()),
            owner: rustix::process::geteuid().as_raw(),
        },
    }
}
