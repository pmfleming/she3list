//! A stop signal while a session daemon still starts, on a private bus.
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/held_startup.rs"]
mod held_startup;

use std::{path::Path, process::Command};

fn private_devices(command: &mut Command, root: &Path) {
    command
        .env("BAR_DAEMON_BACKLIGHT_ROOT", root.join("backlight"))
        .env("BAR_DAEMON_UPDATE_DESKTOP", "0");
}

#[test]
fn a_signal_during_startup_is_kept_for_the_usual_clean_up() {
    // The two that open stores, and the one that starts native providers.
    std::thread::scope(|scope| {
        for (daemon, started) in [
            (
                env!("CARGO_BIN_EXE_activity-daemon"),
                "activity-daemon started",
            ),
            (
                env!("CARGO_BIN_EXE_notification-daemon"),
                "notification-daemon started",
            ),
            (env!("CARGO_BIN_EXE_bar-daemon"), "bar-daemon started"),
        ] {
            scope.spawn(move || {
                held_startup::a_signal_is_kept_until_startup_is_done(
                    daemon,
                    started,
                    private_devices,
                );
            });
        }
    });
}

#[test]
fn a_signal_ends_a_stuck_startup() {
    let daemon = env!("CARGO_BIN_EXE_notification-daemon");
    held_startup::a_signal_ends_a_stuck_startup(daemon, private_devices);
}
