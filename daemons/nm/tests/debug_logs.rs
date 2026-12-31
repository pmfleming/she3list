//! `debug logs` without a daemon.
use std::process::Command;

#[test]
fn without_a_daemon_there_is_no_log_and_the_command_says_so() {
    let folder = tempfile::tempdir().unwrap();
    // A database that a daemon left is not opened.
    let state = folder.path().join("state/nm-daemon");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("logs-turso-v1.db"), "left behind").unwrap();
    for follow in [&[][..], &["--follow"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_nm-daemon"))
            .args(["debug", "logs"])
            .args(follow)
            .env_clear()
            .env("XDG_RUNTIME_DIR", folder.path())
            .env("XDG_STATE_HOME", folder.path().join("state"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "nm-daemon is not running. It alone can read its log, so there is nothing to show \
             until it is started.\n"
        );
    }
}
