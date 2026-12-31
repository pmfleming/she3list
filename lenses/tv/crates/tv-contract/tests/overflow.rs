//! `require_overflow_checks!` in a real build: a crate that uses it compiles only
//! where Cargo turns the checks on, whichever profile and workspace that is.
#![allow(clippy::expect_used, reason = "a test")]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Checks a crate below a workspace root that holds `profiles`.
fn compiles(root: &Path, profiles: &str, arguments: &[&str], flags: &str) -> bool {
    let manifest = format!("[workspace]\nmembers = [\"proved\"]\nresolver = \"3\"\n{profiles}");
    std::fs::write(root.join("Cargo.toml"), manifest).expect("a manifest");
    let output = Command::new(env!("CARGO"))
        .args(["check", "--offline", "-j", "4", "-p", "proved"])
        .args(arguments)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env("RUSTFLAGS", flags)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .expect("cargo");
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() || message.contains("proved for builds with overflow checks"),
        "{message}"
    );
    output.status.success()
}

#[test]
fn a_build_without_overflow_checks_is_refused() {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("overflow-workspace");
    std::fs::create_dir_all(root.join("proved/src")).expect("a folder");
    std::fs::copy(here.join("../../../../Cargo.lock"), root.join("Cargo.lock"))
        .expect("a lock file");
    std::fs::write(
        root.join("proved/Cargo.toml"),
        format!(
            "[package]\nname = \"proved\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             [dependencies]\ntv-contract = {{ path = {:?} }}\n",
            here
        ),
    )
    .expect("a manifest");
    std::fs::write(
        root.join("proved/src/lib.rs"),
        "#![no_std]\ntv_contract::require_overflow_checks!();\n",
    )
    .expect("a source file");

    let on = "[profile.release.package.proved]\noverflow-checks = true\n";
    let release = ["--release"];
    assert!(compiles(&root, "", &[], ""));
    assert!(
        !compiles(&root, "", &release, ""),
        "the default release profile"
    );
    assert!(compiles(&root, on, &release, ""));
    let off = "[profile.dev]\noverflow-checks = false\n";
    assert!(!compiles(&root, off, &[], ""));
    let fast = format!("{on}[profile.fast]\ninherits = \"release\"\n");
    assert!(compiles(&root, &fast, &["--profile", "fast"], ""));
    let late = "-C overflow-checks=off";
    assert!(!compiles(&root, on, &release, late), "flags come last");
}
