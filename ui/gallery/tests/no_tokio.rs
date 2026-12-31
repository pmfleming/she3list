//! The shell has no tokio in it: the owner's rule. The daemons have it, and they
//! are other processes.
//!
//! This looks at what Cargo builds for each crate of the shell by itself
//! (`cargo build -p …`), its tests included. A build of the whole workspace has
//! tokio in it, because the daemons ask for it.

use std::process::Command;

fn tree(package: &str) -> String {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "--locked", "--prefix=none"])
        .args(["--edges=all", "--format={p}", "-p", package])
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

#[test]
fn no_crate_of_the_shell_has_tokio() {
    for package in ["platform", "kit", "gallery"] {
        let tree = tree(package);
        assert!(tree.lines().any(|it| it.starts_with("gpui ")), "{package}");
        assert!(
            !has_tokio(&tree),
            "{package} has tokio; `cargo tree -p {package} -i tokio`"
        );
    }
}

/// The check can see tokio where it is.
#[test]
fn the_neighbour_has_tokio() {
    assert!(has_tokio(&tree("neighbour")));
}
