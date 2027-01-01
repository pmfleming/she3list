//! The crate only describes messages. The shell depends on it and has no tokio, so
//! nothing here may bring a runtime, a bus or a database along.
use std::process::Command;

#[test]
fn nothing_that_runs_comes_with_it() {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--locked", "--prefix=none"])
        .args(["--edges=normal,build", "--format={lib}"])
        .args(["-p", env!("CARGO_PKG_NAME")])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let tree = String::from_utf8(output.stdout).unwrap();
    let crates: Vec<&str> = tree.lines().map(|it| it.trim_end_matches(" (*)")).collect();
    assert!(crates.contains(&"shelllist_daemon_core"), "{tree}");
    for unwanted in [
        "tokio",
        "zbus",
        "async_io",
        "async_net",
        "smol",
        "bluer",
        "pipewire",
        "gpui",
    ] {
        assert!(
            !crates.contains(&unwanted),
            "{unwanted} is in the tree:\n{tree}"
        );
    }
}
