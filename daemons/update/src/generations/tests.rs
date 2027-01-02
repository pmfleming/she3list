use super::{LocalSources, Restart, dependency_path, enumerate, list, page, page_with};
use crate::{config::Config, fs};
use serde_json::json;
use shelllist_daemon_core::socket::{Refused, Rule};
use shelllist_daemon_tokio::frames::refusal;
use std::{os::unix::fs::symlink, path::Path};
use update_api::{
    generations::{Channel, GenerationPage, NoPage, PackageRow, Page, PageContent},
    params::{GenerationParams, GenerationsParams},
    refusals::{NoGenerations, WhyNot},
};

fn of(generation: u64, page: Page, needle: &str) -> GenerationParams {
    GenerationParams {
        generation,
        page,
        query: needle.into(),
        offset: 0,
        revision: None,
    }
}
fn all(page: Page, needle: &str) -> GenerationsParams {
    GenerationsParams {
        page,
        query: needle.into(),
        offset: 0,
        revision: None,
    }
}
fn packages(page: &GenerationPage) -> &[PackageRow] {
    match &page.content {
        PageContent::Packages(rows) => rows,
        other => panic!("these are packages: {other:?}"),
    }
}
fn nothing(why: NoPage) -> PageContent {
    PageContent::Nothing(why)
}

#[test]
fn a_recorded_source_is_hashed_with_sorted_keys_whatever_order_the_file_has() {
    let recorded =
        r#"{"sources":{"/repo":{"src/b.rs":["file",false,"2"],"a.rs":["symlink","b"]}}}"#;
    let sorted = br#"{"a.rs":["symlink","b"],"src/b.rs":["file",false,"2"]}"#;
    let recorded: LocalSources = serde_json::from_str(recorded).unwrap();
    assert_eq!(recorded.hash(Path::new("/repo")), Some(fs::hash(sorted)));
    assert_eq!(recorded.hash(Path::new("/other")), None);
}

/// Two systems: the running one has nothing written down, the older one has.
fn two_systems(root: &Path) -> (Config, String) {
    let config = crate::test_config::config(root);
    let (current, old) = (root.join("current"), root.join("old"));
    for path in [&current, &old] {
        std::fs::create_dir_all(path.join("etc/shelllist")).unwrap();
    }
    symlink(&current, &config.active_system).unwrap();
    symlink(&current, &config.system_profile).unwrap();
    symlink(&current, root.join("profile-11-link")).unwrap();
    symlink(&old, root.join("profile-2-link")).unwrap();
    std::fs::write(
        old.join("etc/shelllist/application-inventory.json"),
        r#"{"packages":[{"name":"editor","version":"1.0"},{"name":"shelllist","kind":"local-helper","version":"0.1"}]}"#,
    )
    .unwrap();
    let old = std::fs::canonicalize(&old).unwrap();
    let old = old.to_str().unwrap().to_owned();
    let state = config.state_directory.join("generations");
    fs::private_directory(&state).unwrap();
    // As an older worker wrote it, with fields that nobody needs.
    let dependencies = json!({"system":old,"dependencies":[
        {"store_path":"/nix/store/x-glibc","name":null},{"store_path":"/nix/store/y-zlib"}]});
    fs::write_json(&dependency_path(&config, &old), &dependencies, 0o644).unwrap();
    let transition = json!({"operation":"rollback","system_after":old,"system_before":"/a",
        "profile_before":"/a","started_at":5,"status":"succeeded","deployed":true});
    fs::write_json(&state.join("transitions.json"), &json!([transition]), 0o644).unwrap();
    (config, old)
}

#[tokio::test]
async fn historical_inventory_is_immutable_and_missing_evidence_is_explicit() {
    let root = tempfile::tempdir().unwrap();
    let (config, old) = two_systems(root.path());
    let read = |generation, kind, needle: &str| {
        let (config, params) = (&config, of(generation, kind, needle));
        async move { page(config, &params).await.unwrap() }
    };
    let found = read(2, Page::Applications, "EDIT").await;
    assert_eq!(packages(&found)[0].package.version.as_deref(), Some("1.0"));
    assert_eq!(found.total, 1);
    assert!(found.updates.is_none(), "only the running system has them");
    assert_eq!(
        read(11, Page::Applications, "").await.content,
        nothing(NoPage::NotRecorded)
    );
    let local = read(2, Page::Local, "").await;
    assert_eq!(packages(&local)[0].package.name, "shelllist");
    assert!(packages(&local)[0].comparison.is_none());
    assert_eq!(
        read(2, Page::Libraries, "ZLIB").await.content,
        PageContent::Libraries(vec!["/nix/store/y-zlib".into()])
    );
    assert_eq!(
        read(11, Page::Libraries, "").await.content,
        nothing(NoPage::NotRecorded)
    );
    let PageContent::Changes {
        changes,
        previous_system,
    } = read(2, Page::Changes, "").await.content
    else {
        panic!("these are changes");
    };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].operation.as_deref(), Some("rollback"));
    assert_eq!(changes[0].started_at, Some(5));
    assert_eq!(changes[0].deployed, Some(true));
    assert_eq!(changes[0].system_after.as_ref(), Some(&old));
    assert_eq!(previous_system, None, "it is not the running system");
    let PageContent::System { parts, restart, .. } = read(2, Page::System, "").await.content else {
        panic!("this is the system");
    };
    assert_eq!(parts[3].version.as_ref(), Some(&old));
    assert!(restart.is_none());
}

#[test]
fn a_search_counts_for_each_system_and_what_nobody_wrote_down_is_unknown() {
    let root = tempfile::tempdir().unwrap();
    let (config, _) = two_systems(root.path());
    let counts = |kind, needle: &str| {
        let found = list(&config, &all(kind, needle)).unwrap();
        let items = found.items.into_iter();
        items
            .map(|it| (it.generation.id, it.matches))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        counts(Page::Applications, "edit"),
        [(11, None), (2, Some(1))]
    );
    assert_eq!(counts(Page::Local, "edit"), [(11, None), (2, Some(0))]);
    assert_eq!(counts(Page::Libraries, "glibc"), [(11, None), (2, Some(1))]);
    assert_eq!(counts(Page::Applications, ""), [(11, None), (2, None)]);
}

#[test]
fn the_first_page_carries_what_an_update_would_do_and_why_it_cannot() {
    let root = tempfile::tempdir().unwrap();
    let (config, _) = two_systems(root.path());
    let first = list(&config, &all(Page::Applications, "")).unwrap();
    let next = first.next_update.expect("it is on the first page");
    assert_eq!(next.blocked, Some(WhyNot::NoBaseline));
    assert!(!next.recovery, "there is no journal to put right");
    assert!(next.plans.is_empty());
    assert!(next.pending.errors[0].starts_with("Base inputs:"));
    let later = GenerationsParams {
        offset: 1,
        revision: Some(first.revision),
        ..all(Page::Applications, "")
    };
    assert!(list(&config, &later).unwrap().next_update.is_none());
}

#[tokio::test]
async fn another_list_and_a_removed_system_are_told_and_bounds_are_kept() {
    let root = tempfile::tempdir().unwrap();
    let (config, _) = two_systems(root.path());
    let system = of(2, Page::System, "");
    let cases = [
        (
            GenerationParams {
                revision: Some("stale".into()),
                ..system.clone()
            },
            Refused::Said(NoGenerations::Changed),
        ),
        (
            of(3, Page::System, ""),
            Refused::Said(NoGenerations::NotKept),
        ),
    ];
    for (params, expected) in cases {
        let error = page(&config, &params).await.unwrap_err();
        assert_eq!(refusal::<NoGenerations>(error), expected);
    }
    for params in [
        GenerationParams {
            offset: 10_001,
            ..system.clone()
        },
        of(2, Page::System, &"x".repeat(201)),
    ] {
        let error = page(&config, &params).await.unwrap_err();
        let Refused::Invalid { field, rule } = refusal::<NoGenerations>(error) else {
            panic!("it breaks a rule");
        };
        match field.as_str() {
            "offset" => assert!(matches!(rule, Rule::Range { most: 10_000, .. })),
            "query" => assert!(matches!(rule, Rule::Length { most: 200, .. })),
            other => panic!("{other} is well"),
        }
    }
    // What is named is the list that was shown, until there is another.
    let shown = list(&config, &all(Page::System, "")).unwrap().revision;
    let again = GenerationParams {
        revision: Some(shown.clone()),
        ..system
    };
    assert_eq!(page(&config, &again).await.unwrap().revision, shown);
    symlink(root.path().join("old"), root.path().join("profile-12-link")).unwrap();
    let error = page(&config, &again).await.unwrap_err();
    assert_eq!(
        refusal::<NoGenerations>(error),
        Refused::Said(NoGenerations::Changed)
    );
}

#[tokio::test]
async fn a_long_page_says_where_the_next_one_begins() {
    let root = tempfile::tempdir().unwrap();
    let (config, _) = two_systems(root.path());
    let packages: Vec<_> = (0..150).map(|i| json!({"name":format!("p{i}")})).collect();
    let inventory = root
        .path()
        .join("old/etc/shelllist/application-inventory.json");
    fs::write_json(&inventory, &json!({"packages":packages}), 0o644).unwrap();
    let first = page(&config, &of(2, Page::Applications, "")).await.unwrap();
    assert_eq!((first.total, first.next_offset), (150, Some(100)));
    let params = GenerationParams {
        offset: 100,
        ..of(2, Page::Applications, "")
    };
    let last = page(&config, &params).await.unwrap();
    assert_eq!((last.total, last.next_offset), (150, None));
    assert_eq!(self::packages(&last).len(), 50);
    assert_eq!(self::packages(&last)[0].package.name, "p100");
}

#[tokio::test]
async fn current_system_page_counts_days_behind_and_compares_the_booted_kernel() {
    let root = tempfile::tempdir().unwrap();
    let config = crate::test_config::config(root.path());
    let (current, booted) = (root.path().join("current"), root.path().join("booted"));
    for (system, version) in [(&current, "6.18.63"), (&booted, "6.18.60")] {
        std::fs::create_dir_all(system.join("kernel-modules/lib/modules").join(version)).unwrap();
        std::fs::write(system.join("kernel"), version).unwrap();
    }
    symlink(&current, &config.active_system).unwrap();
    symlink(&current, &config.system_profile).unwrap();
    symlink(&current, root.path().join("profile-3-link")).unwrap();
    std::fs::create_dir_all(&config.flake_directory).unwrap();
    let rev = |c: &str| c.repeat(40);
    let lock = json!({"version":7,"root":"root","nodes":{
        "root":{"inputs":{"nixpkgs":"nixpkgs","home-manager":"hm"}},
        "nixpkgs":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
            "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev("a"),"lastModified":10*86400}},
        "hm":{"original":{"type":"github","owner":"nix-community","repo":"home-manager","ref":"release-26.05"},
            "locked":{"type":"github","owner":"nix-community","repo":"home-manager","rev":rev("b"),"lastModified":20*86400}}}});
    fs::write_json(&config.flake_directory.join("flake.lock"), &lock, 0o644).unwrap();
    let mut ledger = crate::upstream::Ledger::default();
    let observed = json!({"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev("c"),"lastModified":122*86400,"narHash":"sha256-x"});
    ledger
        .record("nixpkgs", "github:NixOS/nixpkgs/nixos-26.05", &observed, 1)
        .unwrap();
    ledger.save(&config.packages_directory()).unwrap();

    let params = of(3, Page::System, "");
    let read = async |booted: &Path| {
        let page = page_with(&config, &params, booted).await.unwrap();
        assert!(page.updates.is_some(), "it is the running system");
        let PageContent::System {
            parts,
            restart,
            inputs_error,
        } = page.content
        else {
            panic!("this is the system");
        };
        (parts, restart.expect("it runs"), inputs_error)
    };
    let (parts, restart, _) = read(&booted).await;
    let names: Vec<_> = parts.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(
        names,
        ["NixOS", "Linux", "Hyprland", "Home Manager", "System path"]
    );
    let nixpkgs = parts[0].input.as_ref().unwrap();
    assert_eq!(nixpkgs.behind_days, Some(112));
    assert_eq!(nixpkgs.channel, Channel::Stable);
    assert_eq!(nixpkgs.latest.as_ref().unwrap().at, 122 * 86400);
    let home = parts[3].input.as_ref().unwrap();
    assert_eq!((home.behind_days, &*home.follows), (None, "release-26.05"));
    assert_eq!(parts[3].version.as_deref(), Some("bbbbbbbbbbbb"));
    assert_eq!(parts[1].version.as_deref(), Some("6.18.63"));
    assert_eq!(parts[1].running.as_deref(), Some("6.18.60"));
    assert!(restart.needed);
    assert_eq!(restart.changed, ["kernel", "kernel-modules"]);
    // The same closure booted: no restart; a missing lock never hides the page.
    let (_, same, _): (_, Restart, _) = read(&current).await;
    assert!(!same.needed);
    std::fs::remove_file(config.flake_directory.join("flake.lock")).unwrap();
    let (parts, _, error) = read(&current).await;
    assert!(error.is_some());
    assert_eq!(parts.len(), 4);
}

#[tokio::test]
async fn locks_page_lists_pins_and_patches_of_the_current_configuration_only() {
    let root = tempfile::tempdir().unwrap();
    let config = crate::test_config::config(root.path());
    for name in ["current", "old"] {
        std::fs::create_dir_all(root.path().join(name)).unwrap();
    }
    let current = root.path().join("current");
    symlink(&current, &config.active_system).unwrap();
    symlink(&current, &config.system_profile).unwrap();
    symlink(&current, root.path().join("profile-3-link")).unwrap();
    symlink(root.path().join("old"), root.path().join("profile-2-link")).unwrap();
    let flake = &config.flake_directory;
    std::fs::create_dir_all(flake.join("lib")).unwrap();
    std::fs::create_dir_all(flake.join(".git")).unwrap();
    let rev = "4".repeat(40);
    let lock = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"crane":"crane"}},
        "crane":{"original":{"type":"github","owner":"o","repo":"crane","rev":rev},
            "locked":{"type":"github","owner":"o","repo":"crane","rev":rev,"lastModified":7}}}});
    fs::write_json(&flake.join("flake.lock"), &lock, 0o644).unwrap();
    for (file, text) in [
        (
            "lib/greeter.nix",
            "pkgs.tuigreet.overrideAttrs (o: { patches = [ ./a.patch ]; })",
        ),
        (".git/hidden.nix", "pkgs.x.overrideAttrs (o: {})"),
        (
            "update-locks.json",
            r#"{"schema_version":1,"locks":[{"what":"tuigreet","why":"Hide fingerprint prompt"}]}"#,
        ),
    ] {
        std::fs::write(flake.join(file), text).unwrap();
    }
    let found = page(&config, &of(3, Page::Locks, "")).await.unwrap();
    assert_eq!(found.total, 2);
    let PageContent::Locks(locks) = found.content else {
        panic!("these are locks");
    };
    let kinds: Vec<_> = locks.iter().map(|l| (&*l.name, &*l.kind)).collect();
    assert_eq!(
        kinds,
        [("crane", "pinned-commit"), ("tuigreet", "local-patch")]
    );
    assert_eq!(locks[0].since, Some(7));
    assert!(locks[0].declaration.is_none());
    assert_eq!(locks[1].file.as_deref(), Some("lib/greeter.nix"));
    let declared = locks[1].declaration.as_ref().unwrap();
    assert_eq!(declared.why, "Hide fingerprint prompt");
    let one = page(&config, &of(3, Page::Locks, "TUI")).await.unwrap();
    assert_eq!(one.total, 1);
    let old = page(&config, &of(2, Page::Locks, "")).await.unwrap();
    assert_eq!(old.content, nothing(NoPage::OnlyRunning));
}

#[test]
fn package_days_count_from_the_first_newer_version() {
    use crate::test_packages::{candidate, policy};
    let mut versions = [
        candidate("1.0", 10),
        candidate("1.1", 12),
        candidate("1.2", 14),
    ];
    let published = super::behind(&policy(), &versions, Some("1.0"), 20 * 86400);
    assert_eq!(published.unwrap().days, Some(4));
    for version in &mut versions {
        version.age_basis = crate::policy::AgeBasis::FirstObservation;
    }
    let observed = |installed| super::behind(&policy(), &versions, installed, 20 * 86400).unwrap();
    assert_eq!(observed(Some("1.2")).days, Some(0));
    assert_eq!(observed(Some("1.0")).days, Some(8));
    assert_eq!(observed(Some("1.1")).days, Some(6));
    assert_eq!(observed(None).latest, "1.2");
    assert_eq!(observed(None).days, None);
    assert_eq!(super::behind(&policy(), &[], Some("1.0"), 0), None);
}

#[test]
fn all_retained_generations_and_divergent_runtime_states() {
    let root = tempfile::tempdir().unwrap();
    for n in [2, 8, 11] {
        let target = root.path().join(format!("closure-{n}"));
        std::fs::create_dir(&target).unwrap();
        symlink(&target, root.path().join(format!("system-{n}-link"))).unwrap();
    }
    let profile = root.path().join("system");
    symlink(root.path().join("closure-11"), &profile).unwrap();
    let states = || {
        enumerate(
            &profile,
            &root.path().join("closure-2"),
            &root.path().join("closure-8"),
        )
        .unwrap()
    };
    let result = states();
    assert_eq!(
        result.iter().map(|g| g.id).collect::<Vec<_>>(),
        vec![11, 8, 2]
    );
    assert!(result[0].next_boot && result[1].booted && result[2].active);
    symlink(
        root.path().join("closure-2"),
        root.path().join("system-20-link"),
    )
    .unwrap();
    let active: Vec<_> = states().iter().filter(|g| g.active).map(|g| g.id).collect();
    assert_eq!(active, vec![20]);
}
