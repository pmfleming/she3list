use super::*;
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Default)]
struct Fake {
    responses: BTreeMap<String, Vec<u8>>,
    requests: Mutex<Vec<String>>,
}
impl Metadata for Fake {
    async fn get(&self, url: &str) -> Result<Vec<u8>> {
        self.requests.lock().unwrap().push(url.into());
        self.responses.get(url).cloned().context("offline")
    }
}
fn github(repo: &str) -> Source {
    Source::Github {
        repo: repo.into(),
        tag_prefix: "v".into(),
    }
}
fn release(version: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"draft":false,"prerelease":false,"tag_name":format!("v{version}")}))
        .unwrap()
}
fn config(root: &Path) -> Config {
    Config {
        flake_directory: root.join("flake"),
        state_directory: root.join("state"),
        ai_state_directory: root.join("ai"),
        username: "test".into(),
        host_name: "test".into(),
        runtime_path: "/nonexistent".into(),
        manual_inputs: vec![],
        local_build_helper: root.join("helper"),
        vendor: crate::vendor::VendorConfig {
            nixpkgs: root.join("nixpkgs"),
            recipe: root.join("recipe"),
            extensions: root.join("extensions"),
            ca_bundle: root.join("ca"),
            bootstrap: Default::default(),
        },
        deployment_lock: root.join("deployment.lock"),
        active_system: root.join("active"),
        system_profile: root.join("profile"),
        delay_seconds: 1,
        check_seconds: 1,
        stale_seconds: 1,
        notify_interval: 1,
        notification_owner: Default::default(),
    }
}
fn inventory(config: &Config, sources: &[Option<Source>]) {
    let directory = config.active_system.join("etc/shelllist");
    std::fs::create_dir_all(&directory).unwrap();
    fs::write_json(
        &directory.join("application-inventory.json"),
        &json!({"schema_version":1,
        "packages":sources.iter().enumerate().map(|(i, source)| json!({"name":format!("app-{i:03}"),
            "version":"1.0", "scope":"system", "release_source":source})).collect::<Vec<_>>()}),
        0o644,
    )
    .unwrap();
}
#[test]
fn provider_identity_and_channel_validation() {
    let source = github("owner/app");
    assert!(source.validate());
    for repo in [
        "../app",
        "owner/../app",
        "owner/app?bad",
        "https://evil/app",
        "owner/",
    ] {
        assert!(!github(repo).validate());
    }
    assert_eq!(source.parse(&release("2.0")).unwrap(), "2.0");
    for value in [
        json!({"draft":true,"prerelease":false,"tag_name":"v2.0"}),
        json!({"draft":false,"prerelease":true,"tag_name":"v2.0"}),
        json!({"tag_name":"v2.0"}),
        json!({"draft":false,"prerelease":false,"tag_name":"stable"}),
    ] {
        assert!(source.parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    assert!(source.parse(&release("2.0\nmalicious")).is_err());
    assert!(source.parse(&vec![b' '; 2_000_001]).is_err());
    assert_eq!(
        Source::VscodeStable
            .parse(br#"{"productVersion":"1.99.1"}"#)
            .unwrap(),
        "1.99.1"
    );
    assert!(
        Source::VscodeStable
            .parse(br#"{"version":"commit-hash"}"#)
            .is_err()
    );
    assert_eq!(
        Source::ChromeStable
            .parse(br#"[{"version":"130.0.1.2","channel":"Stable","platform":"Linux"}]"#)
            .unwrap(),
        "130.0.1.2"
    );
    assert!(
        Source::ChromeStable
            .parse(br#"[{"version":"130.0.1.2","channel":"Beta","platform":"Linux"}]"#)
            .is_err()
    );
}
#[tokio::test]
async fn checks_are_deduplicated_cached_read_only_and_keep_failed_last_known_versions() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let source = github("owner/app");
    inventory(&config, &[Some(source.clone()), Some(source.clone()), None]);
    let client = Fake {
        responses: BTreeMap::from([(source.url(), release("2.0"))]),
        ..Default::default()
    };
    let at = now();
    assert_eq!(check_with_metadata(&config, &client, at).await.unwrap(), 0);
    assert_eq!(client.requests.lock().unwrap().len(), 1);
    assert_eq!(
        check_with_metadata(&config, &client, at + 1).await.unwrap(),
        0
    );
    assert_eq!(client.requests.lock().unwrap().len(), 1);
    let bytes = std::fs::read(config.state_directory.join(FILE)).unwrap();
    let view = crate::status::applications::report(&config);
    assert_eq!(view["packages"][0]["release"]["version"], "2.0");
    assert_eq!(view["packages"][1]["release"]["version"], "2.0");
    assert_eq!(view["packages"][0]["version"], "1.0");
    assert_eq!(view["packages"][0]["release"]["stale"], false);
    assert!(view["packages"][2]["release"].is_null());
    assert_eq!(
        std::fs::read(config.state_directory.join(FILE)).unwrap(),
        bytes
    );
    let offline = Fake::default();
    assert_eq!(
        check_with_metadata(&config, &offline, at + FRESH_SECONDS)
            .await
            .unwrap(),
        1
    );
    let view = crate::status::applications::report(&config);
    assert_eq!(view["packages"][0]["release"]["version"], "2.0");
    assert_eq!(view["packages"][0]["release"]["checked_at"], at);
    assert_eq!(view["packages"][0]["release"]["stale"], true);
    assert!(view["packages"][0]["release"]["error"].is_string());
    check_with_metadata(&config, &offline, at + FRESH_SECONDS + 1)
        .await
        .unwrap();
    assert_eq!(offline.requests.lock().unwrap().len(), 1);
    assert_eq!(
        check_with_metadata(&config, &client, at + FRESH_SECONDS + RETRY_SECONDS)
            .await
            .unwrap(),
        0
    );
    let recovered = crate::status::applications::report(&config);
    assert!(recovered["packages"][0]["release"]["error"].is_null());
    // A future observation after a clock correction is not called fresh.
    assert_eq!(recovered["packages"][0]["release"]["stale"], true);
    inventory(&config, &[Some(github("different/app"))]);
    let view = crate::status::applications::report(&config);
    assert!(view["packages"][0]["release"]["version"].is_null());
    assert!(view["packages"][0]["release"]["checked_at"].is_null());
}
#[tokio::test]
async fn request_budget_is_fair_and_lock_collision_does_not_fetch() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let sources: Vec<_> = (0..35)
        .map(|i| Some(github(&format!("owner/app{i}"))))
        .collect();
    inventory(&config, &sources);
    let client = Fake::default();
    check_with_metadata(&config, &client, now()).await.unwrap();
    assert_eq!(client.requests.lock().unwrap().len(), MAX_REQUESTS);
    check_with_metadata(&config, &client, now()).await.unwrap();
    assert_eq!(client.requests.lock().unwrap().len(), 35);
    let _held = fs::lock(
        &config.state_directory.join("application-releases.lock"),
        true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        check_with_metadata(&config, &client, now() + FRESH_SECONDS)
            .await
            .unwrap(),
        75
    );
    assert_eq!(client.requests.lock().unwrap().len(), 35);
}
#[tokio::test]
async fn cancellation_leaves_last_atomic_observation_and_releases_lock() {
    struct Pending;
    impl Metadata for Pending {
        async fn get(&self, _: &str) -> Result<Vec<u8>> {
            std::future::pending().await
        }
    }
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let source = github("owner/app");
    inventory(&config, &[Some(source.clone())]);
    let client = Fake {
        responses: BTreeMap::from([(source.url(), release("2.0"))]),
        ..Default::default()
    };
    check_with_metadata(&config, &client, now()).await.unwrap();
    let before = std::fs::read(config.state_directory.join(FILE)).unwrap();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(10),
            check_with_metadata(&config, &Pending, now() + FRESH_SECONDS)
        )
        .await
        .is_err()
    );
    assert_eq!(
        std::fs::read(config.state_directory.join(FILE)).unwrap(),
        before
    );
    assert!(
        fs::lock(
            &config.state_directory.join("application-releases.lock"),
            true
        )
        .unwrap()
        .is_some()
    );
}
#[test]
fn corrupt_oversized_and_symlink_caches_do_not_hide_local_versions() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    inventory(&config, &[Some(github("owner/app"))]);
    std::fs::create_dir(&config.state_directory).unwrap();
    let path = config.state_directory.join(FILE);
    for bytes in [
        b"invalid".to_vec(),
        vec![b' '; MAX_BYTES as usize + 1],
        br#"{"schema_version":2,"entries":[]}"#.to_vec(),
    ] {
        std::fs::write(&path, &bytes).unwrap();
        let report = crate::status::applications::report(&config);
        assert_eq!(report["available"], true);
        assert_eq!(report["packages"][0]["version"], "1.0");
        assert!(report["packages"][0]["release"]["version"].is_null());
        assert_eq!(
            report["packages"][0]["release"]["error"],
            "Release cache unavailable"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
    assert!(load(&config.state_directory).is_err());
}
