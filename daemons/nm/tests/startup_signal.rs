//! A stop signal while the daemon still starts, on a private bus.
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/held_startup.rs"]
mod held_startup;

const DAEMON: &str = env!("CARGO_BIN_EXE_nm-daemon");

#[test]
fn a_signal_during_startup_is_kept_for_the_usual_clean_up() {
    held_startup::a_signal_is_kept_until_startup_is_done(
        DAEMON,
        "nm-daemon D-Bus service started",
        info_log,
    );
}

#[test]
fn a_signal_ends_a_stuck_startup() {
    held_startup::a_signal_ends_a_stuck_startup(DAEMON, info_log);
}

fn info_log(command: &mut std::process::Command, _: &std::path::Path) {
    command.env("NM_DAEMON_STDERR_LOG", "info");
}
