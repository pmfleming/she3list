#[path = "session/declarations.rs"]
mod declarations;
#[path = "session/extra.rs"]
mod extra;
#[path = "session/in_process.rs"]
mod in_process;
#[path = "session/measure.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
mod measure;
#[path = "session/ownership.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland and of the daemon that lends workspaces are JSON"
)]
mod ownership;
#[path = "session/payload.rs"]
mod payload;
#[path = "session/persistence.rs"]
mod persistence;
#[path = "session/placement.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland and of the daemon that lends workspaces are JSON"
)]
mod placement;
#[path = "session/socket.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
mod socket;
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland and of the daemon that lends workspaces are JSON"
)]
mod support;

use anyhow::Result;
use app_api::{
    applications::{CancelOperation, Execute, History, OperationStatus},
    model::OperationStatus as Status,
    params::{
        ApplicationAction as Action, ExecuteParams, HistoryCursor, OperationParams,
        ResourceHistoryParams,
    },
    refusals::{NoHistory, NoOperation},
};
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Answer, Body, Ended, Never, NotDone, Refused, Rule},
};
use support::{Session, begin, no, running, stopped};

const NOT_KNOWN: Refused<NoOperation> = Refused::Said(NoOperation::NotKnown);

fn launch(id: &str) -> ExecuteParams {
    ExecuteParams::of(id, Action::Launch)
}

fn operation(id: &str) -> OperationParams {
    let operation_id = id.into();
    OperationParams { operation_id }
}

#[tokio::test]
async fn what_cannot_be_done_is_refused_and_results_belong_to_their_connection() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let any = |value: &str| Body::write(value, u32::MAX);
    // One byte more than a launch may be, and otherwise a good one.
    let most = Execute::MOST_PARAMS;
    let mut oversized = launch("ok.desktop");
    oversized.request_id = Some(String::new());
    let room = most + 1 - Body::write(&oversized, most)?.length();
    // The length of the text needs three bytes instead of one.
    oversized.request_id = Some("x".repeat(room as usize - 2));
    let oversized = Body::write(&oversized, u32::MAX)?;
    assert_eq!(oversized.length(), most + 1);
    let garbage = Body::write(&[0xff_u8; 3], 3)?;
    for (method, body, expected) in [
        (Execute::NUMBER, oversized, NotDone::TooLarge { most }),
        (u16::MAX, any("anything")?, NotDone::NotServed),
        (Execute::NUMBER, garbage, NotDone::Unreadable),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }
    let ended: Ended<Never> = peer.watch_raw(u16::MAX, any("")?).await?.read()?;
    let not_served = Ended::Refused(Refused::NotDone(NotDone::NotServed));
    assert_eq!(ended, not_served);
    let foreign = ResourceHistoryParams {
        cursor: Some(HistoryCursor {
            target_id: "fail.desktop".into(),
            after_ms: 1,
            epoch: "any".into(),
        }),
        ..ResourceHistoryParams::of("ok.desktop")
    };
    let refused = Refused::<NoHistory>::Invalid {
        field: field_name!("cursor"),
        rule: Rule::Against {
            other: field_name!("target_id"),
        },
    };
    assert_eq!(peer.call::<History>(&foreign).await?, Err(refused));
    assert!(
        !session.state_path("handoff.pid").exists() && !session.state_path("arguments").exists(),
        "rejected calls must not launch"
    );
    // How an operation ended stays known, and only to the connection that began it.
    let mut stranger = session.peer().await?;
    for (target, action, over) in [
        ("ok.desktop", Action::Launch, Status::Completed),
        ("missing.desktop", Action::Close, Status::Failed),
    ] {
        let mut begun = begin(&mut peer, &ExecuteParams::of(target, action)).await?;
        let last = begun.until(over).await?;
        assert_eq!(begun.states.end().await?, Ended::Finished);
        let which = operation(&begun.id);
        let status = peer.call::<OperationStatus>(&which).await?;
        assert_eq!(status.map_err(no)?, last);
        let status = stranger.call::<OperationStatus>(&which).await?;
        assert_eq!(status, Err(NOT_KNOWN));
    }
    session.shutdown().await
}

#[tokio::test]
async fn uwsm_handoffs_report_receipts_failures_timeouts_and_owned_cancellation() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let mut previous_unit = String::new();
    for (action, expected) in [
        (Action::Launch, "ok.desktop"),
        (Action::DesktopAction, "ok.desktop:inspect"),
    ] {
        let params = ExecuteParams {
            desktop_action_id: Some("inspect".into()),
            ..ExecuteParams::of("ok.desktop", action)
        };
        let mut begun = begin(&mut peer, &params).await?;
        let completed = begun.until(Status::Completed).await?;
        assert_eq!(completed.launch_backend.as_deref(), Some("uwsm-app"));
        let scope = completed.launch_scope.as_deref();
        assert_eq!(scope, Some("app-graphical.slice"));
        let args = std::fs::read_to_string(session.state_path("arguments"))?;
        let args = args.lines().collect::<Vec<_>>();
        assert_eq!(&args[..3], ["-t", "service", "-u"]);
        assert!(args[3].starts_with("app-ok@") && args[3].ends_with(".service"));
        assert_ne!(
            args[3], previous_unit,
            "separate launches must have separate units"
        );
        previous_unit = args[3].to_owned();
        assert_eq!(&args[4..], ["--", expected]);
    }
    for (target, message) in [
        ("fail.desktop", "fixture launch rejected"),
        ("slow.desktop", "timed out"),
    ] {
        let mut begun = begin(&mut peer, &launch(target)).await?;
        let failed = begun.until(Status::Failed).await?;
        assert!(failed.message.contains(message), "{failed:?}");
    }
    stopped(session.pid("handoff.pid").await?).await?;
    std::fs::remove_file(session.state_path("handoff.pid"))?;
    let mut begun = begin(&mut peer, &launch("slow.desktop")).await?;
    let pid = session.pid("handoff.pid").await?;
    let which = operation(&begun.id);
    let mut stranger = session.peer().await?;
    let refused = stranger.call::<CancelOperation>(&which).await?;
    assert_eq!(refused, Err(NOT_KNOWN));
    assert!(running(pid));
    let cancelled = peer.call::<CancelOperation>(&which).await?.map_err(no)?;
    assert_eq!(cancelled.status, Status::Cancelled);
    begun.until(Status::Cancelled).await?;
    assert_eq!(begun.states.end().await?, Ended::Finished);
    stopped(pid).await?;
    let again = peer.call::<CancelOperation>(&which).await?;
    assert_eq!(again, Err(NOT_KNOWN), "it is over");
    // Not to watch any more does not cancel.
    std::fs::remove_file(session.state_path("handoff.pid"))?;
    let begun = begin(&mut peer, &launch("slow.desktop")).await?;
    let which = operation(&begun.id);
    let pending = session.pid("handoff.pid").await?;
    peer.stop(begun.states).await?;
    let status = peer.call::<OperationStatus>(&which).await?.map_err(no)?;
    assert!(running(pending) && !status.status.is_over(), "{status:?}");
    // Shutdown must terminate a still-pending handoff, not just explicit cancellations.
    session.shutdown().await?;
    stopped(pending).await
}

#[tokio::test]
async fn fallback_handoff_reports_failures_and_survives_daemon_shutdown() -> Result<()> {
    let mut session = Session::start(false).await?;
    let mut peer = session.peer().await?;
    let mut begun = begin(&mut peer, &launch("ok.desktop")).await?;
    let completed = begun.until(Status::Completed).await?;
    assert_eq!(completed.launch_backend.as_deref(), Some("systemd-run"));
    let args = std::fs::read_to_string(session.state_path("arguments"))?;
    assert!(args.lines().any(|arg| arg == "--scope"));
    let mut begun = begin(&mut peer, &launch("fail.desktop")).await?;
    let failure = begun.until(Status::Failed).await?;
    assert!(failure.message.contains("fixture launch rejected"));
    let pid = session.pid("direct.pid").await?;
    assert!(running(pid), "completion must not wait for the app to exit");
    drop(peer);
    session.shutdown().await?;
    assert!(
        running(pid),
        "shutdown must leave a launched application running"
    );
    Ok(())
}
