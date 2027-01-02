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
        "turso",
        "gpui",
    ] {
        assert!(
            !crates.contains(&unwanted),
            "{unwanted} is in the tree:\n{tree}"
        );
    }
}

/// The shell builds this crate, and with `serde_json` in its manifest a `Value` would be
/// back in a message before long. (The tests have it, for what the daemons keep in files.)
#[test]
fn it_asks_for_no_json() {
    let manifest = include_str!("../Cargo.toml");
    let (asked, _) = manifest.split_once("[dev-dependencies]").unwrap();
    let asked = asked.lines().filter_map(|line| line.split_once(" = "));
    let asked: Vec<&str> = asked.map(|(name, _)| name.trim()).collect();
    assert!(asked.contains(&"serde"), "{asked:?}");
    assert!(!asked.contains(&"serde_json"), "{asked:?}");
    assert!(!asked.contains(&"schemars"), "{asked:?}");
}
