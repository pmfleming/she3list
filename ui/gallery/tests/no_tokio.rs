//! The shell has no tokio in it: the owner's rule. The daemons have it, and they
//! are other processes.
//!
//! `cargo build -p …` gives a crate the features it asks for. `cargo build
//! --workspace` gives it what all members together ask for, so the tokio of the
//! daemons gets into that build of the shell. That is harmless in zbus 6, which
//! uses tokio only on a thread inside a tokio runtime (`ui/platform/tests/bus.rs`
//! runs in both builds), and harmful in the crates GPUI has its own D-Bus from.

use std::process::Command;

fn tree(options: &[&str]) -> String {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--locked", "--prefix=none"])
        .args(["--format={p} [{f}]"])
        .args(options)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo tree: {errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn has_tokio(tree: &str) -> bool {
    tree.lines()
        .any(|it| it.starts_with("tokio ") || it.starts_with("tokio-"))
}

/// Its tests included.
#[test]
fn no_crate_of_the_shell_has_tokio() {
    let packages = [
        "platform",
        "kit",
        "frame",
        "sample",
        "media",
        "time-weather",
        "gallery",
        "shell",
    ];
    for package in packages {
        let tree = tree(&["--edges=all", "-p", package]);
        assert!(tree.lines().any(|it| it.starts_with("gpui ")), "{package}");
        assert!(
            !has_tokio(&tree),
            "{package} has tokio; `cargo tree -p {package} -i tokio`"
        );
    }
}

/// The engine depends on nothing at all, and GPUI least of all: that is why it can
/// be proved. The same goes for what a panel knows and decides.
#[test]
fn the_cores_stand_alone() {
    for package in ["kit-core", "media-core", "time-weather-core"] {
        let tree = tree(&["--edges=normal,build", "-p", package]);
        assert_eq!(tree.lines().count(), 1, "{tree}");
    }
}

/// The check can see tokio where it is.
#[test]
fn the_neighbour_has_tokio() {
    assert!(has_tokio(&tree(&["-p", "neighbour"])));
}

/// ashpd and oo7 do not compile with both runtimes, and zbus 5 starts a tokio
/// runtime inside the shell. A daemon that needs one of them must use another
/// major version than GPUI does, or be built apart from the shell.
#[test]
fn no_member_gives_tokio_to_the_crates_of_gpui() {
    let shell = tree(&["-p", "shell"]);
    let ours = |line: &&str| {
        let name = line.split(' ').next();
        matches!(name, Some("ashpd" | "oo7")) || line.starts_with("zbus v5")
    };
    // Name and version, without the features.
    let of_gpui = |line: &&str| {
        let package = line.split(" [").next().unwrap();
        shell.lines().any(|it| it.starts_with(package))
    };
    let all = tree(&["--workspace"]);
    let found: Vec<_> = all.lines().filter(ours).filter(of_gpui).collect();
    assert!(!found.is_empty(), "GPUI's D-Bus crates have changed");
    for line in found {
        assert!(!line.contains("tokio"), "{line}");
    }
}
