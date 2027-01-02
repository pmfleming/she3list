// Whether the session ends, or only this daemon is stopped: by a person, or to start it
// anew. Only the first is the end that a cleanup may be switched on for.
//
// The user's own systemd knows it. A session that ends, by logging out as much as by turning
// the machine off, stops `graphical-session.target`, and this unit with it, as a part of it.
// That target then has a job of the kind `stop`, which waits until this unit has stopped.
// Who stops or restarts only this unit gives the target no job, and who restarts the target
// gives it one of another kind.
//
// It is asked and nothing is changed. Everything else than that one answer is a no.
use anyhow::{Context as _, Result};
use std::time::Duration;
use zbus::{Connection, OwnedObjectPath, Proxy, proxy};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const MANAGER_AT: &str = "/org/freedesktop/systemd1";
const UNIT: &str = "org.freedesktop.systemd1.Unit";
const JOB: &str = "org.freedesktop.systemd1.Job";
const SESSION: &str = "graphical-session.target";
// The answer is a few words of a process on this machine. The unit has a minute to stop in.
const PATIENCE: Duration = Duration::from_secs(3);

pub(crate) async fn session_ends() -> bool {
    let asked = tokio::time::timeout(PATIENCE, job_of_the_session());
    let asked = asked.await.context("No answer in time").flatten();
    match asked {
        Ok(Some(job)) if job == "stop" => true,
        Ok(job) => {
            tracing::info!(job, "the session goes on without this daemon");
            false
        }
        Err(error) => {
            tracing::warn!("whether the session ends is not known: {error:#}");
            false
        }
    }
}
// What systemd is about to do with the session, if anything.
async fn job_of_the_session() -> Result<Option<String>> {
    let connection = Connection::session().await?;
    let manager = at(&connection, MANAGER_AT, MANAGER).await?;
    let unit: OwnedObjectPath = manager.call("GetUnit", &(SESSION,)).await?;
    let unit = at(&connection, unit.as_str(), UNIT).await?;
    // Zero, and a path that is none, when there is none.
    let (job, path): (u32, OwnedObjectPath) = unit.get_property("Job").await?;
    if job == 0 {
        return Ok(None);
    }
    let job = at(&connection, path.as_str(), JOB).await?;
    Ok(Some(job.get_property("JobType").await?))
}
// Never from a cache: what counts is what holds now.
async fn at<'p>(
    connection: &Connection,
    path: &'p str,
    interface: &'static str,
) -> zbus::Result<Proxy<'p>> {
    proxy::Builder::new(connection)
        .destination(SYSTEMD)
        .path(path)
        .interface(interface)
        .cache_properties(proxy::CacheProperties::No)
        .build()
        .await
}
