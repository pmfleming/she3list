use super::{
    FILE, FRESH_SECONDS, MAX_BYTES, MAX_REQUESTS, RETRY_SECONDS, Source, check_with_metadata, load,
    report,
};
use crate::{config::Config, fs, job::now, vendor::discovery::Metadata};
use anyhow::{Context, Result};
use serde_json::json;
use std::{collections::BTreeMap, path::Path, sync::Mutex, time::Duration};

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
        "/app",
        "owner/app/extra",
        "owner/..",
        "owner/é",
    ] {
        assert!(!github(repo).validate());
    }
    for length in [100, 101] {
        assert_eq!(
            github(&format!("{}/app", "o".repeat(length))).validate(),
            length == 100
        );
        assert_eq!(
            github(&format!("owner/{}", "a".repeat(length))).validate(),
            length == 100
        );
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
#[test]
fn catalogues_select_numeric_stable_versions_only() {
    let archive = Source::Archive {
        project: "acl".into(),
    };
    assert!(archive.validate());
    assert_eq!(
        archive.url(),
        "https://download.savannah.gnu.org/releases/acl/"
    );
    assert_eq!(
        archive
            .parse(
                br#"
        <a href="acl-2.9.tar.gz">old</a>
        <a href="acl-2.10.tar.xz">release</a>
        <a href="acl-02.010.tar.gz">same numeric key, lower lexical tie</a>
        <a href="acl-2.8.src.tar.gz">legacy</a>
        <a href="acl-3.0-rc1.tar.gz">prerelease</a>
        <a href="acl-3.0.tar.gz.sig">signature only</a>
        <a href="attr-9.0.tar.gz">different project</a>
        <a href="https://example.org/acl-9.0.tar.gz">external</a>
        <a href="acl-9.0/acl-9.0.tar.gz">nested</a>
        <a href="acl-999999999999999999999999.tar.gz">overflow</a>
    "#
            )
            .unwrap(),
        "2.10"
    );
    for bytes in [
        b"<html>Unavailable</html>".as_slice(),
        b"acl-3.0.tar.gz",
        b"\xff",
    ] {
        assert!(archive.parse(bytes).is_err());
    }
    assert!(archive.parse(&vec![b' '; 2_000_001]).is_err());
    let yubico = Source::Archive {
        project: "libfido2".into(),
    };
    assert_eq!(
        yubico.url(),
        "https://developers.yubico.com/libfido2/Releases/"
    );
    assert_eq!(
        yubico
            .parse(br#"<a href="libfido2-1.17.0.tar.gz">release</a>"#)
            .unwrap(),
        "1.17.0"
    );
    for project in ["../acl", "acl?redirect=evil", "bash", "unknown"] {
        let invalid = Source::Archive {
            project: project.into(),
        };
        assert!(!invalid.validate());
        assert!(invalid.parse(b"{}").is_err());
    }
    let gnome = Source::Gnome {
        project: "adwaita-icon-theme".into(),
    };
    assert!(gnome.validate());
    assert_eq!(
        gnome.url(),
        "https://download.gnome.org/sources/adwaita-icon-theme/cache.json"
    );
    let mut releases = json!({});
    for version in ["3.38.0", "3.39.99", "3.38.90", "50.0", "51.beta", "51.rc"] {
        releases[version] = json!({"tar.xz":format!("series/adwaita-icon-theme-{version}.tar.xz")});
    }
    releases["99.0"] = json!({"sha256sum":"99/adwaita-icon-theme-99.0.sha256sum"});
    releases["98.0"] = json!({"tar.xz":"98/different-project-98.0.tar.xz"});
    let mut value = json!([4, {"adwaita-icon-theme":releases}, {}, {}]);
    assert_eq!(
        gnome.parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
        "50.0"
    );
    value[1]["adwaita-icon-theme"]
        .as_object_mut()
        .unwrap()
        .remove("50.0");
    assert_eq!(
        gnome.parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
        "3.38.0"
    );
    value[0] = json!(5);
    assert!(gnome.parse(&serde_json::to_vec(&value).unwrap()).is_err());
    assert!(
        gnome
            .parse(br#"[4, {"another-project":{}}, {}, {}]"#)
            .is_err()
    );
    assert!(
        !Source::Gnome {
            project: "../other".into()
        }
        .validate()
    );
}

#[tokio::test]
async fn catalogue_sources_populate_status_and_replace_obsolete_github_identity() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let old = Source::Github {
        repo: "Yubico/libfido2".into(),
        tag_prefix: "".into(),
    };
    inventory(&config, &[Some(old)]);
    assert_eq!(
        check_with_metadata(&config, &Fake::default(), now())
            .await
            .unwrap(),
        1
    );
    let yubico = Source::Archive {
        project: "libfido2".into(),
    };
    let gnome = Source::Gnome {
        project: "adwaita-icon-theme".into(),
    };
    inventory(
        &config,
        &[
            Some(yubico.clone()),
            Some(yubico.clone()),
            Some(gnome.clone()),
            None,
        ],
    );
    let client = Fake {
        responses: BTreeMap::from([
            (yubico.url(), br#"<a href="libfido2-1.17.0.tar.gz">release</a>"#.to_vec()),
            (gnome.url(), br#"[4,{"adwaita-icon-theme":{"50.0":{"tar.xz":"50/adwaita-icon-theme-50.0.tar.xz"}}},{},{}]"#.to_vec()),
        ]),
        ..Default::default()
    };
    assert_eq!(
        check_with_metadata(&config, &client, now()).await.unwrap(),
        0
    );
    assert_eq!(client.requests.lock().unwrap().len(), 2);
    assert_eq!(load(&config.state_directory).unwrap().entries.len(), 2);
    let view = report(&config);
    for index in [0, 1] {
        assert_eq!(view["packages"][index]["release"]["version"], "1.17.0");
        assert!(view["packages"][index]["release"]["error"].is_null());
    }
    assert_eq!(view["packages"][2]["release"]["version"], "50.0");
    assert!(view["packages"][3]["release"].is_null());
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
    let view = report(&config);
    assert_eq!(view["packages"][0]["release"]["version"], "2.0");
    assert_eq!(view["packages"][1]["release"]["version"], "2.0");
    assert_eq!(view["packages"][0]["version"], "1.0");
    assert!(view["packages"][0].get("release_source").is_none());
    assert!(view.get("latest_version").is_none());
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
    let view = report(&config);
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
    let recovered = report(&config);
    assert!(recovered["packages"][0]["release"]["error"].is_null());
    // A future observation after a clock correction is not called fresh.
    assert_eq!(recovered["packages"][0]["release"]["stale"], true);
    inventory(&config, &[Some(github("different/app"))]);
    let view = report(&config);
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
        let report = report(&config);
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
