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
async fn ai_updates_resolve_changed_local_graphs_with_real_nix() {
    let mut f = Fixture::new();
    f.config.local_build_helper = std::env::var_os("UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER")
        .expect("set the absolute native local-build executable path")
        .into();
    // Nix only replaces its own store links, not Fixture's non-store dummy link.
    fs::remove_file(f.root().join("ai/current")).unwrap();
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
    fs::write(
        consumer.join("flake.nix"),
        r#"{
      inputs.legacy.url = "git+file:../retired";
      outputs = { self, legacy }: { payload = legacy.outPath; };
    }"#,
    )
    .unwrap();
    commit(&consumer);
    let root_flake = |legacy: bool| {
        format!(
            r#"{{
      inputs.nixpkgs-unstable.url = "path:{root}/upstream";
      inputs.consumer.url = "git+file:{root}/consumer";
      {legacy}
      outputs = {{ self, consumer, ... }}: {{
        checks.x86_64-linux.pi-extensions = consumer.payload;
        packages.x86_64-linux.aiTools = consumer.payload;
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
    fs::write(
        consumer.join("flake.nix"),
        r#"{
      inputs.sibling.url = "git+file:../sibling";
      outputs = { self, sibling }: { payload = sibling.outPath; };
    }"#,
    )
    .unwrap();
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

    f.ai(false).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "activated");
    assert_eq!(
        fs::read(f.profile("ai/current").join("payload")).unwrap(),
        b"sibling"
    );
    assert_eq!(f.read("flake/flake.lock"), stale_lock);
    let first = f.json("ai/receipt.json");
    let persistent = f.read("ai/flake.lock");
    assert_eq!(
        f.json("ai/flake.lock")["nodes"].as_object().unwrap().len(),
        2
    );
    assert!(
        !String::from_utf8(persistent.clone())
            .unwrap()
            .contains("/nix/store/")
    );
    f.ai(false).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "current");

    // A tracked dirty sibling edit changes the receipt without any root commit
    // or remote-pin change. Repeated runs reuse content-addressed snapshots.
    fs::write(f.root().join("sibling/payload"), "dirty sibling").unwrap();
    f.ai(false).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "activated");
    assert_eq!(
        fs::read(f.profile("ai/current").join("payload")).unwrap(),
        b"dirty sibling"
    );
    let changed = f.json("ai/receipt.json");
    assert_eq!(first["revision"], changed["revision"]);
    assert_eq!(first["lock_hash"], changed["lock_hash"]);
    assert_ne!(first["resolved_lock_hash"], changed["resolved_lock_hash"]);
    assert_eq!(f.read("ai/flake.lock"), persistent);
    assert_eq!(f.read("flake/flake.lock"), stale_lock);
    f.ai(false).await.unwrap();
    assert_eq!(f.json("status.json")["phase"], "current");
}
