//! A stop signal while the daemon still starts, on a private bus.
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/held_startup.rs"]
mod held_startup;

const DAEMON: &str = env!("CARGO_BIN_EXE_storage-daemon");

fn private_home(command: &mut std::process::Command, root: &std::path::Path) {
    let config = root.join("config.json");
    std::fs::create_dir(root.join("Projects")).unwrap();
    let text = serde_json::json!({
        "home": root, "workspace_roots": [root.join("Projects")], "agent_scratch": null,
    });
    std::fs::write(&config, text.to_string()).unwrap();
    command.env("STORAGE_DAEMON_CONFIG", config);
}

#[test]
fn a_signal_during_startup_ends_the_daemon_normally() {
    // It logs nothing about its start.
    held_startup::a_signal_is_kept_until_startup_is_done(DAEMON, "", private_home);
}

#[test]
fn a_signal_ends_a_stuck_startup() {
    held_startup::a_signal_ends_a_stuck_startup(DAEMON, private_home);
}
