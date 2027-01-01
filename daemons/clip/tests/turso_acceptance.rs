//! Fast package checks; the real isolated desktop rehearsal is the Rust example.
//! cargo test --test turso_acceptance
//! cargo run --example turso_acceptance -- --binary target/release/clip-daemon --nested
#[allow(dead_code)]
#[path = "../examples/turso_acceptance.rs"]
mod rehearsal;

use std::{fs, path::Path};

const UNIT: &str = "share/systemd/user/clip-daemon.service";

fn package(root: &Path) {
    for dir in ["bin", "share/systemd/user"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("bin/clip-daemon"), "inert; must never execute").unwrap();
    let unit = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/systemd/clip-daemon.service");
    let unit = fs::read_to_string(unit).unwrap();
    fs::write(
        root.join(UNIT),
        unit.replace("@out@", root.to_str().unwrap()),
    )
    .unwrap();
}

#[test]
fn package_has_one_collector_and_starts_the_installed_daemon() {
    let root = tempfile::tempdir().unwrap();
    package(root.path());
    assert_eq!(
        rehearsal::inspect_package(root.path()).unwrap(),
        root.path().join("bin/clip-daemon")
    );
    let units: Vec<_> =
        fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/systemd"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
    assert_eq!(units, ["clip-daemon.service"]);
}

#[test]
fn package_rejects_wrong_binary_and_extra_collectors() {
    let root = tempfile::tempdir().unwrap();
    package(root.path());
    let unit = fs::read_to_string(root.path().join(UNIT)).unwrap();
    let other = unit.replace(root.path().to_str().unwrap(), "/wrong");
    fs::write(root.path().join(UNIT), other).unwrap();
    assert!(rehearsal::inspect_package(root.path()).is_err());
    package(root.path());
    let named = root.path().join("share/dbus-1/services");
    fs::create_dir_all(&named).unwrap();
    assert!(rehearsal::inspect_package(root.path()).is_err());
    fs::remove_dir_all(root.path().join("share/dbus-1")).unwrap();
    fs::write(
        root.path().join("share/systemd/user/extra.service"),
        "[Service]",
    )
    .unwrap();
    assert!(rehearsal::inspect_package(root.path()).is_err());
}

#[test]
fn runtime_has_no_legacy_engine_or_bootstrap_dependency() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in [
        "Cargo.toml",
        "../../Cargo.toml",
        "../../Cargo.lock",
        "../../flake.nix",
        "default.nix",
        "src/lib.rs",
        "src/main.rs",
        "packaging/systemd/clip-daemon.service",
    ] {
        let text = fs::read_to_string(root.join(name)).unwrap().to_lowercase();
        for forbidden in [
            "clipboard-history-client-sdk",
            "clipboard-history-core",
            "rustc_bootstrap",
            "ringboard",
        ] {
            assert!(!text.contains(forbidden), "{name} retains {forbidden}");
        }
    }
}
