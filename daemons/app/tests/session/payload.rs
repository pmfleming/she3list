//! The largest answers, and a reader that does not take them.
use super::{
    NOT_KNOWN, launch, operation,
    support::{self, Peer, Session, begin, no, query},
};
use anyhow::{Context, Result, ensure};
use app_api::{
    applications::{OperationStatus, Query, Refresh, Revision, WindowsChanged},
    model::OperationStatus as Status,
    params::QueryParams,
};
use shelllist_daemon_core::{
    api::Call as _,
    socket::{Refused, Unknown},
};
use tokio::time::{Duration, sleep, timeout};

fn only(id: &str) -> QueryParams {
    QueryParams {
        query: id.into(),
        limit: 1,
        ..QueryParams::default()
    }
}

/// Makes an application whose row has `comment`, which is in letters of two and four bytes.
async fn large(session: &Session, peer: &mut Peer, bytes: usize) -> Result<String> {
    let comment = "é🦀".repeat(bytes / 6) + &"x".repeat(bytes % 6);
    let path = session.root.path().join("data/applications/large.desktop");
    let entry = "[Desktop Entry]\nType=Application\nName=Large fixture\nExec=true\nComment=";
    std::fs::write(path, format!("{entry}{comment}\n"))?;
    let absent = peer.call::<Refresh>(&only("absent-fixture")).await?;
    ensure!(absent.map_err(no)?.applications.is_empty());
    Ok(comment)
}

/// The daemon measures at times of its own, so this stays a little below the limit. The
/// exact byte is in the tests of `app-api`.
#[tokio::test]
async fn a_result_near_the_limit_arrives_and_a_larger_one_is_said_to_be_too_large() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let limit = Query::MOST_ANSWER as usize;
    let comment = large(&session, &mut peer, limit - 64 * 1024).await?;
    let page = query(&mut peer, &only("large.desktop")).await?;
    ensure!(page.applications.len() == 1, "one row");
    let identity = &page.applications[0].identity;
    ensure!(identity.id == "large.desktop" && identity.comment == comment);
    large(&session, &mut peer, limit).await?;
    let refused = peer.call::<Query>(&only("large.desktop")).await?;
    let refused = refused.err().context("more than the limit")?;
    assert_eq!(refused, Refused::Unknown(Unknown::TooLarge));
    peer.call::<Revision>(&()).await?.map_err(no)?;
    ensure!(!session.state_path("arguments").exists(), "only reads");
    session.shutdown().await
}

async fn stalled_reader_owner_isolation(daemon_workers: usize) -> Result<()> {
    let mut session = Session::start_with(true, daemon_workers, false).await?;
    // A second fake slow target permits two independently owned accepted handoffs.
    let entries = session.root.path().join("data/applications");
    std::fs::copy(
        entries.join("slow.desktop"),
        entries.join("slow-peer.desktop"),
    )?;
    let mut stalled = session.peer().await?;
    let mut healthy = session.peer().await?;
    let bytes = Query::MOST_ANSWER as usize - 64 * 1024;
    large(&session, &mut healthy, bytes).await?;
    let mut windows = healthy.watch::<WindowsChanged>(&()).await?;
    windows.state().await?;
    let theirs = begin(&mut stalled, &launch("slow.desktop")).await?;
    let own = begin(&mut healthy, &launch("slow-peer.desktop")).await?;
    let pid_a = session.pid("handoff.pid").await?;
    let pid_b = session.pid("handoff-peer.pid").await?;
    // Stop reading only this peer. The five seconds for a frame, real kernel backpressure
    // and the clean-up of the service are exercised.
    stalled.hang();
    stalled.ask::<Query>(&only("large.desktop")).await?;
    let which = operation(&own.id);
    let mut reads = 0;
    timeout(support::DEADLINE, async {
        while support::running(pid_a) {
            ensure!(support::running(pid_b), "healthy handoff cancelled");
            healthy.call::<Revision>(&()).await?.map_err(no)?;
            let status = healthy.call::<OperationStatus>(&which).await?;
            let status = status.map_err(no)?;
            ensure!(status.status == Status::Running, "{status:?}");
            reads += 1;
            sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    })
    .await
    .context("stalled reader did not retire owner")??;
    ensure!(reads > 1, "fixture did not exercise pending write");
    let which = operation(&theirs.id);
    let status = healthy.call::<OperationStatus>(&which).await?;
    assert_eq!(status, Err(NOT_KNOWN));
    healthy.stop(windows).await?;
    drop(stalled);
    // Disconnect is cancellation, not evidence of effect rollback or replay.
    drop(healthy);
    support::stopped(pid_b).await?;
    session.shutdown().await
}

#[tokio::test]
async fn a_reader_that_hangs_ends_alone_with_one_worker() -> Result<()> {
    stalled_reader_owner_isolation(1).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reader_that_hangs_ends_alone_with_two_workers() -> Result<()> {
    stalled_reader_owner_isolation(2).await
}
