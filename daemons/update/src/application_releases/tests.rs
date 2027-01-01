use super::{
    FRESH_SECONDS, MAX_REQUESTS, RETRY_SECONDS, Source, check_with_metadata, load, report,
};
use crate::{
    config::Config, fs, job::now, test_config::config, test_metadata::Metadata as Fake,
    vendor::discovery::Metadata,
};
use anyhow::Result;
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};
use update_api::{
    observations::CheckedRelease,
    software::{Applications, Installed, Release},
};

/// What is installed, when the system says so.
fn known(config: &Config) -> Vec<Installed> {
    match report(config) {
        Applications::Known(inventory) => inventory.packages,
        Applications::Unknown { why } => panic!("{why}"),
    }
}
fn named(config: &Config, name: &str) -> Installed {
    let mut packages = known(config).into_iter();
    packages.find(|it| it.package.name == name).unwrap()
}
fn releases(config: &Config) -> Vec<Option<Release>> {
    known(config).into_iter().map(|it| it.release).collect()
}
/// What the last checks left behind.
fn kept(config: &Config) -> Vec<CheckedRelease> {
    let database = config
        .state_directory
        .join(shelllist_update_store::FILE_NAME);
    let releases = shelllist_update_store::public::releases(&database);
    releases.unwrap().unwrap_or_default()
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

#[test]
fn official_electrum_and_android_catalogues_filter_channels_and_compare_numerically() {
    let html = br#"<a href="4.9.1/">old</a><a href="4.10.0/">latest</a><a href="5.0rc1/">rc</a><a href="https://evil/99.0/">external</a>"#;
    assert_eq!(Source::ElectrumStable.parse(html).unwrap(), "4.10.0");
    assert!(Source::ElectrumStable.parse(b"no releases").is_err());
    let xml = br#"<products><product name="Android Studio"><channel status="release"><build version="Rabbit | 2026.2.2 Patch 1"/><build version="Rabbit | 2026.2.2"/></channel><channel status="eap"><build version="2027.1.1"/></channel></product></products>"#;
    assert_eq!(
        Source::AndroidStudioStable.parse(xml).unwrap(),
        "2026.2.2.1"
    );
    assert!(
        Source::AndroidStudioStable
            .parse(b"<product name=\"Other\"/>")
            .is_err()
    );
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
fn kernel_latest_stable_excludes_release_candidates_and_eol() {
    let source = Source::KernelStable;
    assert!(source.validate());
    assert_eq!(source.url(), "https://www.kernel.org/releases.json");
    let mut value = json!({"latest_stable":{"version":"6.19.2"},"releases":[
        {"moniker":"mainline","version":"7.0-rc1","iseol":false},
        {"moniker":"stable","version":"6.19.2","iseol":false},
        {"moniker":"longterm","version":"6.12.99","iseol":false}
    ]});
    assert_eq!(
        source.parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
        "6.19.2"
    );
    for version in ["7.0-rc1", "6.12.99", "99.0", "6..2", ""] {
        value["latest_stable"]["version"] = json!(version);
        assert!(source.parse(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    value["latest_stable"]["version"] = json!("6.19.2");
    value["releases"][1]["iseol"] = json!(true);
    assert!(source.parse(&serde_json::to_vec(&value).unwrap()).is_err());
    // A final mainline release can be latest_stable before the first patch.
    value["releases"][1]["iseol"] = json!(false);
    value["releases"][1]["moniker"] = json!("mainline");
    assert_eq!(
        source.parse(&serde_json::to_vec(&value).unwrap()).unwrap(),
        "6.19.2"
    );
    assert!(source.parse(br#"{"releases":[]}"#).is_err());
}

#[tokio::test]
async fn system_versions_flow_from_generation_through_release_cache() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let hyprland = github("hyprwm/Hyprland");
    inventory(
        &config,
        &[Some(Source::KernelStable), Some(hyprland.clone())],
    );
    let manifest = config
        .active_system
        .join("etc/shelllist/application-inventory.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    data["packages"][0]["name"] = json!("linux");
    data["packages"][0]["version"] = json!("6.18.9");
    data["packages"][1]["name"] = json!("hyprland");
    data["packages"][1]["version"] = json!("0.53.0");
    fs::write_json(&manifest, &data, 0o644).unwrap();
    let client = Fake {
        responses: BTreeMap::from([
            (Source::KernelStable.url(), br#"{"latest_stable":{"version":"6.19.2"},"releases":[{"moniker":"stable","version":"6.19.2","iseol":false}]}"#.to_vec()),
            (hyprland.url(), release("0.54.0")),
        ]),
        ..Default::default()
    };
    let at = now();
    assert_eq!(check_with_metadata(&config, &client, at).await.unwrap(), 0);
    let kernel = named(&config, "linux");
    let release = kernel.release.unwrap();
    assert_eq!(kernel.package.version.as_deref(), Some("6.18.9"));
    assert_eq!(release.version.as_deref(), Some("6.19.2"));
    assert_eq!(release.source, Source::KernelStable.url());
    let compositor = named(&config, "hyprland");
    let release = compositor.release.unwrap();
    assert_eq!(compositor.package.version.as_deref(), Some("0.53.0"));
    assert_eq!(release.version.as_deref(), Some("0.54.0"));
    assert_eq!(client.requests.lock().unwrap().len(), 2);
    assert_eq!(
        check_with_metadata(&config, &Fake::default(), at + FRESH_SECONDS)
            .await
            .unwrap(),
        1
    );
    let failed = named(&config, "linux").release.unwrap();
    assert_eq!(failed.version.as_deref(), Some("6.19.2"));
    assert!(failed.stale);
    assert_eq!(failed.checked_at, Some(at));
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
    assert_eq!(load(&config.state_directory).unwrap().len(), 2);
    let found = releases(&config);
    for release in &found[..2] {
        let release = release.as_ref().unwrap();
        assert_eq!(release.version.as_deref(), Some("1.17.0"));
        assert_eq!(release.error, None);
    }
    let gnome = found[2].as_ref().unwrap();
    assert_eq!(gnome.version.as_deref(), Some("50.0"));
    assert!(found[3].is_none());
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
    let expires = at + FRESH_SECONDS;
    let retry = expires + RETRY_SECONDS;
    assert_eq!(check_with_metadata(&config, &client, at).await.unwrap(), 0);
    assert_eq!(client.requests.lock().unwrap().len(), 1);
    assert_eq!(
        check_with_metadata(&config, &client, at + 1).await.unwrap(),
        0
    );
    assert_eq!(client.requests.lock().unwrap().len(), 1);
    let before = kept(&config);
    let found = known(&config);
    for installed in &found[..2] {
        let release = installed.release.as_ref().unwrap();
        assert_eq!(release.version.as_deref(), Some("2.0"));
        assert!(!release.stale);
    }
    assert_eq!(found[0].package.version.as_deref(), Some("1.0"));
    assert!(found[2].release.is_none());
    assert_eq!(kept(&config), before, "a report changes nothing");
    let offline = Fake::default();
    assert_eq!(
        check_with_metadata(&config, &offline, expires)
            .await
            .unwrap(),
        1
    );
    let old = releases(&config).remove(0).unwrap();
    assert_eq!(old.version.as_deref(), Some("2.0"));
    assert_eq!(old.checked_at, Some(at));
    assert!(old.stale);
    assert!(old.error.is_some());
    check_with_metadata(&config, &offline, expires + 1)
        .await
        .unwrap();
    assert_eq!(offline.requests.lock().unwrap().len(), 1);
    assert_eq!(
        check_with_metadata(&config, &client, retry).await.unwrap(),
        0
    );
    let recovered = releases(&config).remove(0).unwrap();
    assert_eq!(recovered.error, None);
    // A future observation after a clock correction is not called fresh.
    assert!(recovered.stale);
    inventory(&config, &[Some(github("different/app"))]);
    let other = releases(&config).remove(0).unwrap();
    assert_eq!((other.version, other.checked_at), (None, None));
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
    let before = kept(&config);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(10),
            check_with_metadata(&config, &Pending, now() + FRESH_SECONDS)
        )
        .await
        .is_err()
    );
    assert_eq!(kept(&config), before);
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
fn a_broken_store_does_not_hide_what_is_installed() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    inventory(&config, &[Some(github("owner/app"))]);
    std::fs::create_dir(&config.state_directory).unwrap();
    let path = config
        .state_directory
        .join(shelllist_update_store::FILE_NAME);
    std::fs::write(&path, "invalid").unwrap();
    let found = known(&config).remove(0);
    assert_eq!(found.package.version.as_deref(), Some("1.0"));
    let release = found.release.unwrap();
    assert_eq!(release.version, None);
    assert_eq!(release.error.as_deref(), Some("Release cache unavailable"));
    assert!(release.stale);
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid");
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
    assert!(load(&config.state_directory).is_err());
}
#[test]
fn a_record_that_breaks_a_rule_is_not_believed() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let good = CheckedRelease {
        source: github("owner/app").into(),
        version: Some("2.0".into()),
        checked_at: Some(90),
        attempted_at: 100,
        error: None,
    };
    let load = |release: &CheckedRelease| {
        fs::private_directory(&config.state_directory).unwrap();
        let database = config
            .state_directory
            .join(shelllist_update_store::FILE_NAME);
        let row = ("row".to_owned(), serde_json::to_string(release).unwrap());
        shelllist_update_store::Store::open(&database, true, true)
            .unwrap()
            .replace("releases", &[row])
            .unwrap();
        load(&config.state_directory)
    };
    assert_eq!(load(&good).unwrap()[0].stored(), good);
    let broken: [fn(&mut CheckedRelease); 8] = [
        |it| it.version = Some("bad\nversion".into()),
        |it| it.version = None,
        |it| it.checked_at = None,
        |it| it.checked_at = Some(253_402_300_800),
        |it| it.attempted_at = 0,
        |it| it.error = Some("x".repeat(513)),
        |it| it.source = github("../app").into(),
        |it| (it.version, it.checked_at) = (None, None),
    ];
    for (index, breaks) in broken.into_iter().enumerate() {
        let mut release = good.clone();
        breaks(&mut release);
        assert!(load(&release).is_err(), "{index}");
    }
}
