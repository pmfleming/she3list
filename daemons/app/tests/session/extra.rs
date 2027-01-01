use super::support::{self, Session, applications, begin, query, refresh, row};
use anyhow::Result;
use app_api::{
    applications::Execute,
    model::{ApplicationPage, OperationStatus as Status},
    params::{ApplicationAction as Action, ExecuteParams, QueryParams},
    refusals::NotBegun,
};
use shelllist_daemon_core::socket::Refused;

const CHANGED: Refused<NotBegun> = Refused::Said(NotBegun::Changed);

#[tokio::test]
async fn metadata_only_refresh_replaces_launch_behavior_and_rejects_old_revision() -> Result<()> {
    let mut session = Session::start(false).await?;
    let mut peer = session.peer().await?;
    // The real public query selects the application before its metadata changes;
    // ranking-score permutations are not part of this user-facing contract.
    let only = QueryParams {
        query: "OK".into(),
        ..QueryParams::default()
    };
    let original = query(&mut peer, &only).await?;
    assert_eq!(original.applications.len(), 1);
    assert_eq!(original.applications[0].identity.id, "ok.desktop");
    let revision = original.revision;
    let directory = session.root.path().join("data");
    let entry_path = directory.join("applications/ok.desktop");
    let original_entry = std::fs::read_to_string(&entry_path)?;
    // Every launch-only metadata change must invalidate an otherwise identical
    // row; changing several fields at once could hide a missing revision input.
    for (from, to) in [
        ("Exec=true\n", "Exec=changed-command\n"),
        ("Exec=true\n", "Exec=true\nTerminal=true\n"),
        ("Exec=true\n", "Exec=true\nPath=/changed\n"),
        ("Exec=true\n", "Exec=true\nDBusActivatable=true\n"),
        ("Exec=true --inspect", "Exec=changed-action --inspect"),
    ] {
        std::fs::write(&entry_path, original_entry.replace(from, to))?;
        let changed = refresh(&mut peer).await?;
        assert_ne!(revision, changed.revision, "{to}");
    }
    std::fs::write(
        &entry_path,
        format!(
            "[Desktop Entry]\nType=Application\nName=ok\nExec=updated-command --flag\nTerminal=true\nPath={}\nActions=inspect;\n[Desktop Action inspect]\nName=Inspect\nExec=updated-action --inspect\n",
            directory.display()
        ),
    )?;
    let refreshed = refresh(&mut peer).await?;
    assert_ne!(revision, refreshed.revision);
    let stale = ExecuteParams {
        expected_revision: Some(revision),
        ..ExecuteParams::of("ok.desktop", Action::Launch)
    };
    assert_eq!(peer.call::<Execute>(&stale).await?, Err(CHANGED));
    for (action, expected) in [
        (Action::Launch, "--\nupdated-command\n--flag\n"),
        (Action::DesktopAction, "--\nupdated-action\n--inspect\n"),
    ] {
        let params = ExecuteParams {
            desktop_action_id: Some("inspect".into()),
            ..ExecuteParams::of("ok.desktop", action)
        };
        let mut begun = begin(&mut peer, &params).await?;
        begun.until(Status::Completed).await?;
        assert_eq!(
            std::fs::read_to_string(session.state_path("terminal-arguments"))?,
            expected
        );
        assert_eq!(
            std::fs::read_to_string(session.state_path("working-directory"))?.trim(),
            directory.to_str().unwrap()
        );
        let arguments = std::fs::read_to_string(session.state_path("arguments"))?;
        for required in [
            "--service-type=exec",
            "--property=ExitType=cgroup",
            "--same-dir",
        ] {
            assert!(arguments.lines().any(|arg| arg == required), "{arguments}");
        }
    }
    session.shutdown().await
}

#[tokio::test]
async fn row_actions_ignore_unrelated_activity_but_reject_changed_targets() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    session
        .compositor
        .set(r#"[{"address":"0x123","class":"ok","workspace":{"id":1,"name":"1"},"pid":0,"title":"before","focusHistoryID":0}]"#);
    let original = refresh(&mut peer).await?;
    let row_revision = |page: &ApplicationPage| row(page, "ok.desktop").unwrap().revision;
    let expected = row_revision(&original);
    session.compositor.set(r#"[{"address":"0x123","class":"ok","workspace":{"id":1,"name":"1"},"pid":0,"title":"after","focusHistoryID":1},{"address":"0x456","class":"fail","workspace":{"id":1,"name":"1"},"pid":0,"focusHistoryID":0}]"#);
    let changed = refresh(&mut peer).await?;
    assert_ne!(original.revision, changed.revision);
    assert_eq!(expected, row_revision(&changed));
    let params = ExecuteParams {
        window_id: Some("window-123".into()),
        expected_revision: Some(expected),
        ..ExecuteParams::of("ok.desktop", Action::FocusWindow)
    };
    let strict = ExecuteParams {
        expected_revision: Some(original.revision),
        ..params.clone()
    };
    let rejected = peer.call::<Execute>(&strict).await?;
    assert_eq!(rejected, Err(CHANGED), "the number of a page stays strict");
    let mut begun = begin(&mut peer, &params).await?;
    begun.until(Status::Completed).await?;

    // A newly opened target window must invalidate Close-all's observed scope,
    // even though unrelated window changes above did not invalidate this row.
    session.compositor.set(
        r#"[{"address":"0x123","class":"ok","workspace":{"id":1,"name":"1"},"pid":0},{"address":"0x789","class":"ok","workspace":{"id":1,"name":"1"},"pid":0}]"#,
    );
    let changed = refresh(&mut peer).await?;
    assert_ne!(expected, row_revision(&changed));
    for action in [
        Action::Activate,
        Action::Launch,
        Action::Close,
        Action::CloseWindow,
        Action::FocusWindow,
        Action::MoveToWorkspace,
        Action::DesktopAction,
    ] {
        let stale = ExecuteParams {
            action,
            ..params.clone()
        };
        let rejected = peer.call::<Execute>(&stale).await?;
        assert_eq!(rejected, Err(CHANGED), "{action:?}");
    }
    // A row token cannot authorize a different application.
    let other = ExecuteParams {
        expected_revision: Some(row_revision(&changed)),
        ..ExecuteParams::of("fail.desktop", Action::Launch)
    };
    assert_eq!(peer.call::<Execute>(&other).await?, Err(CHANGED));
    session.shutdown().await
}

#[tokio::test]
async fn compositor_failures_and_reconnects_reconcile_without_host_desktop_access() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    session.compositor.set("invalid json");
    assert!(!refresh(&mut peer).await?.hyprland_available);
    session
        .compositor
        .set(r#"[{"address":"0x123","class":"ok","workspace":{"id":1,"name":"1"},"pid":0,"title":"fixture-window"},{"address":"0x0","pid":0,"class":"ok","workspace":{"id":1,"name":"1"}},{"address":"0x456","pid":0,"class":"ok","workspace":{"id":1,"name":"1"},"mapped":false}]"#);
    session.compositor.disconnect();
    tokio::time::timeout(support::DEADLINE, async {
        loop {
            let page = applications(&mut peer).await?;
            let app = &row(&page, "ok.desktop")?.runtime;
            if app.running {
                assert_eq!(
                    app.instances.len(),
                    1,
                    "invalid and unmapped windows must not appear"
                );
                return Result::<()>::Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await??;
    session.shutdown().await
}

#[tokio::test]
async fn compositor_replacement_exits_nonzero_and_drains_history() -> Result<()> {
    let mut session = Session::start(true).await?;
    session.replace_compositor_session().await
}

#[tokio::test]
async fn mutation_capabilities_retry_failure_cache_success_and_reset_on_process_restart()
-> Result<()> {
    let mut session = Session::start(true).await?;
    session
        .compositor
        .set(r#"[{"address":"0x123","class":"ok","workspace":{"id":1},"pid":0}]"#);
    let focus = ExecuteParams {
        window_id: Some("window-123".into()),
        ..ExecuteParams::of("ok.desktop", Action::FocusWindow)
    };
    let mut peer = session.peer().await?;
    for (available, expected) in [
        (false, Status::Failed),
        (true, Status::Completed),
        (true, Status::Completed),
    ] {
        session.compositor.capabilities(available);
        begin(&mut peer, &focus).await?.until(expected).await?;
    }
    let checks = session.compositor.capability_checks();
    assert_eq!(checks.iter().filter(|c| *c == "j/status").count(), 2);
    assert_eq!(checks.iter().filter(|c| *c == "j/version").count(), 1);
    assert_eq!(checks.iter().filter(|c| c.starts_with("eval ")).count(), 1);
    session.restart().await?;
    let mut peer = session.peer().await?;
    let mut begun = begin(&mut peer, &focus).await?;
    begun.until(Status::Completed).await?;
    assert_eq!(
        session.compositor.capability_checks().len(),
        checks.len() + 3
    );
    session.shutdown().await
}
