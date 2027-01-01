//! The shell has no tokio in it: the owner's rule. The daemons have it, and they
//! are other processes.
//!
//! `cargo build -p …` gives a crate the features it asks for. `cargo build
//! --workspace` gives it what all members together ask for, so the tokio of the
//! daemons gets into that build of the shell. That is harmless in zbus 6, which
//! uses tokio only on a thread inside a tokio runtime (`ui/platform/tests/bus.rs`
//! runs in both builds), and harmful in the crates GPUI has its own D-Bus from.

use std::path::Path;
use std::process::Command;

fn cargo(arguments: &[&str]) -> String {
    let output = Command::new(env!("CARGO"))
        .args(arguments)
        .args(["--offline", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo {arguments:?}: {errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn tree(options: &[&str]) -> String {
    cargo(&[&["tree", "--prefix=none", "--format={p} [{f}]"], options].concat())
}

/// The members of the workspace below one of its folders, so that a new crate is
/// checked without anybody thinking of it.
fn members(folder: &str) -> Vec<String> {
    let metadata = cargo(&["metadata", "--format-version=1", "--no-deps"]);
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    let folder = Path::new(metadata["workspace_root"].as_str().unwrap()).join(folder);
    let packages = metadata["packages"].as_array().unwrap().iter();
    packages
        .filter(|it| Path::new(it["manifest_path"].as_str().unwrap()).starts_with(&folder))
        .map(|it| it["name"].as_str().unwrap().to_owned())
        .collect()
}

fn has_tokio(tree: &str) -> bool {
    tree.lines()
        .any(|it| it.starts_with("tokio ") || it.starts_with("tokio-"))
}

/// Its tests included.
#[test]
fn no_crate_of_the_shell_has_tokio() {
    let packages = members("ui");
    for known in [
        "shell",
        "gallery",
        "client",
        "client-gpui",
        "audio-core",
        "media-core",
        "time-weather-core",
        "battery-core",
    ] {
        assert!(packages.iter().any(|it| it == known), "{packages:?}");
    }
    for package in &packages {
        let tree = tree(&["--edges=all", "-p", package]);
        assert!(
            !has_tokio(&tree),
            "{package} has tokio; `cargo tree -p {package} -i tokio`"
        );
    }
}

/// The engine has nothing in it but itself, and GPUI least of all: that is why it
/// can be proved. The same goes for what a panel knows and decides. The macro of the
/// contracts is allowed: it runs while compiling and leaves nothing in the crate.
#[test]
fn the_cores_stand_alone() {
    let mut cores = members("ui");
    cores.retain(|it| it.ends_with("-core"));
    for known in [
        "kit-core",
        "audio-core",
        "media-core",
        "time-weather-core",
        "battery-core",
    ] {
        assert!(cores.iter().any(|it| it == known), "{cores:?}");
    }
    for package in &cores {
        let built_in = tree(&["--edges=normal,build,no-proc-macro", "-p", package]);
        assert_eq!(built_in.lines().count(), 1, "{built_in}");
        let direct = tree(&["--edges=normal,build", "--depth=1", "-p", package]);
        let others = direct.lines().skip(1);
        let others: Vec<_> = others
            .filter(|it| !it.starts_with("tv-contract "))
            .collect();
        assert!(others.is_empty(), "{package} depends on {others:?}");
    }
}

/// The check can see tokio where it is. And the daemons and the shell share one
/// version of zbus 6, in which only the daemons turn tokio on.
#[test]
fn the_daemons_have_tokio_and_the_same_zbus() {
    let zbus = |package: &str| {
        let tree = tree(&["-p", package]);
        let line = tree.lines().find(|it| it.starts_with("zbus v6"));
        let line = line.unwrap_or_else(|| panic!("{package} does not use zbus 6"));
        let (version, features) = line.split_once(" [").unwrap();
        let features = features.split([',', ']']);
        let tokio = features.into_iter().any(|it| it == "tokio");
        (version.to_owned(), tokio, has_tokio(&tree))
    };
    // The shell has no daemon to talk to yet, so only the tests use zbus 6 here.
    let ours = tree(&["--edges=all", "-p", "platform"]);
    let ours = ours.lines().find(|it| it.starts_with("zbus v6")).unwrap();
    let (version, features) = ours.split_once(" [").unwrap();
    assert!(!features.contains("tokio"), "{ours}");
    for daemon in ["shelllist-daemon-tokio", "storage-daemon", "bar-daemon"] {
        assert_eq!(zbus(daemon), (version.to_owned(), true, true), "{daemon}");
    }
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
