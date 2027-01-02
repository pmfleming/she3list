use super::{Catalog, Observations, Release, SettingsStore, ask, compose};
use anyhow::{Context, Result};
use shelllist_daemon_core::{
    api::{Call as _, Daemon as _},
    blocking_caller::CannotConnect,
    socket::{Answer, Body, Opening, Refused},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream, Watched,
};
use std::sync::Arc;
use update_api::{
    UpdateDaemon, examples,
    refusals::NoWorker,
    session,
    software::{
        Applications, Installed, Inventory, Package, Release as Offered, Software, Tool,
        ToolRelease, ToolReport,
    },
};

#[test]
fn update_ownership_and_release_states_are_domain_facts() -> Result<()> {
    use super::{ReleaseState as State, UpdateRoute as Route};
    let (_root, catalog, mut observations) = fixture()?;
    let snapshot = compose(&catalog, &SettingsStore::default(), &observations);
    let vendor = &snapshot.entries[0].installations[0];
    assert_eq!(vendor.update_route, Some(Route::Vendor));
    assert_eq!(vendor.release_state, Some(State::Newer));
    packages(&mut observations)[0].package.vendor_tool = None;
    packages(&mut observations)[0].package.kind = Some("local-helper".into());
    let snapshot = compose(&catalog, &SettingsStore::default(), &observations);
    assert_eq!(
        snapshot.entries[0].installations[0].update_route,
        Some(Route::Local)
    );
    assert_eq!(
        snapshot.entries[0].installations[0].release_state,
        Some(State::Local)
    );
    let mut release = Release {
        version: Some("2.0".into()),
        source: "official".into(),
        checked_at: Some(10),
        attempted_at: Some(10),
        stale: false,
        error: None,
    };
    assert_eq!(
        super::release_state(Some(&release), Some("2.0"), Route::Nixos),
        State::Current
    );
    for local in ["2", "2.0.0", "2.0.0.0"] {
        assert_eq!(
            super::release_state(Some(&release), Some(local), Route::Nixos),
            State::Current
        );
    }
    release.version = Some("1.2.0".into());
    assert_eq!(
        super::release_state(Some(&release), Some("1.2"), Route::Nixos),
        State::Current
    );
    assert_eq!(
        super::release_state(Some(&release), Some("1.1.99"), Route::Nixos),
        State::Newer
    );
    assert_eq!(
        super::release_state(Some(&release), Some("1.2.0-beta"), Route::Nixos),
        State::Different
    );
    release.version = Some("2.0".into());
    assert_eq!(
        super::release_state(Some(&release), Some("3.0"), Route::Nixos),
        State::Different
    );
    assert_eq!(
        super::release_state(Some(&release), Some("1.9b"), Route::Nixos),
        State::Different
    );
    release.stale = true;
    assert_eq!(
        super::release_state(Some(&release), Some("1.0"), Route::Nixos),
        State::Cached
    );
    release.error = Some("reader unavailable".into());
    assert_eq!(
        super::release_state(Some(&release), Some("1.0"), Route::Nixos),
        State::Failed
    );
    Ok(())
}

fn fixture() -> Result<(tempfile::TempDir, Catalog, Observations)> {
    let root = tempfile::tempdir()?;
    for (id, name, category) in [
        ("editor", "Editor", "Development"),
        ("untracked", "Untracked", ""),
    ] {
        std::fs::write(
            root.path().join(format!("{id}.desktop")),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={id}\nCategories={category};\n"
            ),
        )?;
    }
    let catalog = Catalog::from_paths(vec![root.path().to_owned()]);
    let editor = |scope: &str, version: &str, tool: Option<&str>| Package {
        scope: scope.into(),
        name: "editor-package".into(),
        version: Some(version.into()),
        desktop_ids: vec!["editor.desktop".into()],
        vendor_tool: tool.map(Into::into),
        ..Package::default()
    };
    let untracked = Package {
        scope: "system".into(),
        name: "Untracked".into(),
        version: Some("3.0".into()),
        kind: Some("command-line".into()),
        ..Package::default()
    };
    let packages = [
        editor("system", "1.0", Some("codex")),
        editor("user:test", "0.9", None),
        untracked,
    ];
    let inventory = Inventory {
        active_system: "/nix/store/abc-system".into(),
        observed_at: 100,
        packages: packages.map(installed).into(),
        total: 3,
    };
    let observations = Observations {
        said: Some(Software {
            applications: Applications::Known(inventory),
            tools: vec![tool(
                Some("2.0"),
                Some("2.1"),
                Some("https://example.test/releases/2.1"),
            )],
        }),
        error: None,
    };
    Ok((root, catalog, observations))
}

fn installed(package: Package) -> Installed {
    let release = None;
    Installed { package, release }
}

fn packages(observations: &mut Observations) -> &mut Vec<Installed> {
    match observations.said.as_mut().map(|it| &mut it.applications) {
        Some(Applications::Known(inventory)) => &mut inventory.packages,
        _ => panic!("nothing is known"),
    }
}

/// The tool `codex`, looked for without a fault.
fn tool(installed: Option<&str>, latest: Option<&str>, source: Option<&str>) -> ToolReport {
    ToolReport {
        installed_version: installed.map(Into::into),
        latest_version: latest.map(Into::into),
        latest_release: source.map(|it| ToolRelease {
            version: latest.unwrap_or_default().into(),
            source: it.into(),
            published_at: None,
        }),
        last_successful_check: Some(100),
        last_attempt: Some(101),
        stale: false,
        error: None,
        ..examples::tool()
    }
}

/// An update daemon that knows one answer.
struct Updates(Answer<Software, NoWorker>);

impl FrameService for Updates {
    const OPENING: Opening = UpdateDaemon::OPENING;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        let name = session::Software::NAME;
        (method == session::Software::NUMBER).then(|| ServedMethod::new(name, None, None))
    }
    fn stream(&self, _: u16) -> Option<ServedStream> {
        None
    }
    async fn call(&self, _: Asker, _: u16, _: Body) -> Body {
        session::Software::write_answer(&self.0).unwrap()
    }
    async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
        unreachable!()
    }
    async fn gone(&self, _: &Caller) {}
}

#[tokio::test]
async fn the_update_daemon_is_asked_at_its_socket_and_why_it_cannot_say_is_kept() -> Result<()> {
    // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
    let runtime = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in("/tmp")?;
    let socket = runtime.path().join("update-daemon.sock");
    let error = ask(Some(socket.clone())).await.unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&CannotConnect::NotRunning));
    let refused = |why| Err(Refused::Said(why));
    for (answer, says) in [
        (Ok(examples::software()), None),
        (refused(NoWorker::NotReached), Some("does not start")),
        (refused(NoWorker::OtherBuild), Some("from another build")),
        (refused(NoWorker::Silent), Some("nothing in time")),
        (Err(Refused::Failed { ticket: 7 }), Some("7")),
    ] {
        let listener = FrameListener::bind(runtime.path(), UpdateDaemon::SOCKET).await?;
        let served = Arc::new(Updates(answer));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let serving = listener.serve(served, FrameLimits::default(), async {
            let _ = stopped.await;
        });
        let serving = tokio::spawn(serving);
        let asked = ask(Some(socket.clone())).await;
        match says {
            None => assert_eq!(asked?, examples::software()),
            Some(says) => {
                let error = format!("{:#}", asked.unwrap_err());
                assert!(error.contains(says), "{error}");
            }
        }
        let _ = stop.send(());
        serving.await??;
    }
    Ok(())
}

/// That nobody knows is not that nothing is installed.
#[test]
fn what_the_update_daemon_does_not_know_is_said_with_its_reason() -> Result<()> {
    let (_root, catalog, mut observations) = fixture()?;
    let said = observations.said.as_mut().context("nothing said")?;
    let why = "no system is active".to_owned();
    said.applications = Applications::Unknown { why: why.clone() };
    let snapshot = compose(&catalog, &SettingsStore::default(), &observations);
    assert!(!snapshot.inventory_available);
    assert_eq!(snapshot.error, Some(why));
    assert_eq!(snapshot.entries.len(), 2);
    Ok(())
}

#[test]
fn identity_scopes_shared_packages_and_missing_worker_remain_distinct() -> Result<()> {
    let (_root, catalog, mut observations) = fixture()?;
    let settings = SettingsStore::default();
    let snapshot = compose(&catalog, &settings, &observations);
    let editor = &snapshot.entries[0];
    assert_eq!(
        (&*editor.id, &*editor.name, &*editor.category),
        ("editor.desktop", "Editor", "code")
    );
    assert_eq!(editor.installations.len(), 2);
    let versions = editor
        .installations
        .iter()
        .map(|i| {
            (
                i.declared_version.as_deref(),
                i.active_version.as_deref(),
                i.release.as_ref().and_then(|r| r.version.as_deref()),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        versions,
        [
            (Some("1.0"), Some("2.0"), Some("2.1")),
            (Some("0.9"), None, None)
        ]
    );
    assert!(
        snapshot.entries[1].installations.is_empty(),
        "display names never establish identity"
    );
    assert_eq!(snapshot.entries.len(), 3);
    assert_eq!(snapshot.entries[2].kind, "command-line");
    for _ in 0..2 {
        let desktops = ["editor.desktop", "untracked.desktop"];
        packages(&mut observations).push(installed(Package {
            scope: "zz-shared".into(),
            name: "shared".into(),
            desktop_ids: desktops.map(Into::into).into(),
            ..Package::default()
        }));
    }
    let shared = compose(&catalog, &settings, &observations);
    assert_eq!(
        shared.entries[0].installations.len(),
        3,
        "duplicate observations collapse"
    );
    assert_eq!(
        shared.entries[0].installations[2],
        shared.entries[1].installations[0]
    );
    packages(&mut observations).reverse();
    let reversed = compose(&catalog, &settings, &observations);
    assert_eq!(
        (shared.entries, shared.revision),
        (reversed.entries, reversed.revision)
    );
    let missing = compose(
        &catalog,
        &settings,
        &Observations {
            said: None,
            error: Some("worker offline".into()),
        },
    );
    assert!(!missing.inventory_available);
    assert_eq!(missing.entries.len(), 2);
    assert!(missing.entries.iter().all(|r| r.installations.is_empty()));
    assert_eq!(missing.error.as_deref(), Some("worker offline"));
    Ok(())
}

#[test]
fn release_precedence_fallback_and_staleness_preserve_observation_provenance() -> Result<()> {
    let (_root, catalog, mut observations) = fixture()?;
    let fallback = Offered {
        version: Some("1.1".into()),
        source: "package-source".into(),
        checked_at: Some(90),
        attempted_at: Some(91),
        stale: false,
        error: Some("retained diagnostic".into()),
    };
    packages(&mut observations)[0].release = Some(fallback);
    for (tool, (version, attempted, active, source, stale)) in [
        (
            ToolReport {
                tool: Tool::Pi,
                ..tool(None, None, None)
            },
            ("1.1", 91, None, "package-source", false),
        ),
        (
            tool(Some("2.0"), Some("2.1"), None),
            ("1.1", 91, Some("2.0"), "package-source", false),
        ),
        (
            ToolReport {
                last_attempt: None,
                stale: true,
                error: Some("build failed".into()),
                ..tool(None, Some("2.1"), Some("tool-source"))
            },
            ("2.1", 100, None, "tool-source", true),
        ),
        (
            tool(None, Some("2.1"), Some("tool-source")),
            ("2.1", 101, None, "tool-source", false),
        ),
    ] {
        observations.said.as_mut().context("nothing said")?.tools = vec![tool];
        for unavailable in [false, true] {
            observations.error = unavailable.then(|| "offline".into());
            let snapshot = compose(&catalog, &SettingsStore::default(), &observations);
            let installation = &snapshot.entries[0].installations[0];
            assert_eq!(installation.active_version.as_deref(), active);
            assert_eq!(
                installation.version_origin,
                if active.is_some() {
                    "active-profile"
                } else {
                    "generation"
                }
            );
            assert_eq!(installation.stale, unavailable);
            assert_eq!(
                installation.release,
                Some(Release {
                    version: Some(version.into()),
                    source: source.into(),
                    checked_at: Some(if source == "tool-source" { 100 } else { 90 }),
                    attempted_at: Some(attempted),
                    stale: stale || unavailable,
                    error: (source == "package-source").then(|| "retained diagnostic".into()),
                })
            );
        }
    }
    Ok(())
}

#[test]
fn an_unavailable_worker_marks_what_it_said_before_as_stale() -> Result<()> {
    let (_root, catalog, mut cached) = fixture()?;
    cached.error = Some("the update daemon is away for now".into());
    let stale = compose(&catalog, &SettingsStore::default(), &cached);
    assert!(!stale.inventory_available);
    assert_eq!(stale.entries.len(), 3);
    assert!(
        stale
            .entries
            .iter()
            .flat_map(|r| &r.installations)
            .all(|i| { i.stale && i.release.as_ref().is_none_or(|r| r.stale) })
    );
    Ok(())
}
