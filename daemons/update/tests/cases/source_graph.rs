//! Opt-in, network-free regression using real Nix and the production helper.
//! Outputs are already-realised source paths: no package compilation or activation.
use crate::common::Fixture;
use std::{fs, path::Path, process::Command};
use update_worker::process::Runner;

fn commit(path: &Path) {
    for args in [
        vec!["init", "-q", "--template="],
        vec!["add", "."],
        vec!["commit", "-qm", "fixture"],
    ] {
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-C"
                ])
                .arg(path)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success()
        );
    }
}

#[tokio::test]
#[ignore = "requires real Nix store access and UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER"]
async fn source_preparation_resolves_changed_local_graphs_with_real_nix() {
    let mut f = Fixture::new();
    f.config.local_build_helper = std::env::var_os("UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER")
        .expect("set the absolute native local-build executable path")
        .into();
    // Deliberately bypass every subprocess double in Fixture.
    f.config.runtime_path = std::env::var("PATH").unwrap();
    f.runner = Runner::new(f.config.runtime_path.as_str());
    for name in ["consumer", "retired", "sibling", "upstream"] {
        let path = f.root().join(name);
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("flake.nix"),
            "{ inputs = {}; outputs = { self }: {}; }",
        )
        .unwrap();
        fs::write(path.join("payload"), name).unwrap();
        commit(&path);
    }
    let consumer = f.root().join("consumer");
    let consumer_input = |input: &str, directory: &str| {
        fs::write(
            consumer.join("flake.nix"),
            format!(
                r#"{{
          inputs.{input}.url = "git+file:../{directory}";
          outputs = {{ self, {input} }}: {{ payload = {input}.outPath; }};
        }}"#
            ),
        )
        .unwrap();
    };
    consumer_input("legacy", "retired");
    commit(&consumer);
    let root_flake = |legacy: bool| {
        format!(
            r#"{{
      inputs.nixpkgs-unstable.url = "path:{root}/upstream";
      inputs.consumer.url = "git+file:{root}/consumer";
      {legacy}
      outputs = {{ self, consumer, ... }}: {{
        packages.x86_64-linux.fixture = consumer.payload;
      }};
    }}"#,
            root = f.root().display(),
            legacy = if legacy {
                format!(
                    "inputs.retired.url = \"git+file:{}/retired\"; inputs.consumer.inputs.legacy.follows = \"retired\";",
                    f.root().display()
                )
            } else {
                String::new()
            }
        )
    };
    fs::write(f.config.flake_directory.join("flake.nix"), root_flake(true)).unwrap();
    fs::remove_file(f.config.flake_directory.join("flake.lock")).unwrap();
    let flake = format!("path:{}", f.config.flake_directory.display());
    assert!(
        Command::new("nix")
            .args(["flake", "lock", &flake])
            .status()
            .unwrap()
            .success()
    );
    let stale_lock = f.read("flake/flake.lock");

    // Same failure shape as the host: remove the root follows override, retain
    // the old Git pin, and change the consumer's topology in its current worktree.
    fs::write(
        f.config.flake_directory.join("flake.nix"),
        root_flake(false),
    )
    .unwrap();
    f.commit("retire old root input without refreshing local pins");
    consumer_input("sibling", "sibling");
    fs::remove_dir_all(f.root().join("retired")).unwrap();
    // Prove this graph really fails without local-source preparation.
    let stage = f.source().stage().await.unwrap();
    let broken = Command::new("nix")
        .args([
            "flake",
            "update",
            "nixpkgs-unstable",
            "--flake",
            &format!("path:{}", stage.path.display()),
            "--output-lock-file",
            stage.temporary.path().join("bad.lock").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!broken.status.success());
    let error = String::from_utf8_lossy(&broken.stderr);
    assert!(
        error.contains("../retired") && error.contains("does not exist"),
        "{error}"
    );

    async fn prepare(f: &Fixture, expected: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut stage = f.source().stage().await.unwrap();
        f.source().prepare(&mut stage).await.unwrap();
        let resolved = stage.lock().unwrap();
        let persistent = f.source().prune(&stage, &resolved).await.unwrap();
        let output = Command::new("nix")
            .args([
                "eval",
                "--raw",
                "--no-update-lock-file",
                &format!(
                    "path:{}#packages.x86_64-linux.fixture",
                    stage.path.display()
                ),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let path = String::from_utf8(output.stdout).unwrap();
        assert_eq!(
            fs::read(Path::new(&path).join("payload")).unwrap(),
            expected
        );
        (resolved, persistent)
    }
    let first = prepare(&f, b"sibling").await;
    assert_eq!(prepare(&f, b"sibling").await, first);
    assert!(
        !String::from_utf8(first.1.clone())
            .unwrap()
            .contains("/nix/store/")
    );
    fs::write(f.root().join("sibling/payload"), "dirty sibling").unwrap();
    let changed = prepare(&f, b"dirty sibling").await;
    assert_ne!(first.0, changed.0);
    assert_eq!(first.1, changed.1);
    assert_eq!(prepare(&f, b"dirty sibling").await, changed);
    assert_eq!(f.read("flake/flake.lock"), stale_lock);
}
