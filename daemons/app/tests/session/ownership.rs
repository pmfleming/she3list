//! A private bus with units of systemd, and a private compositor; no running desktop is
//! modified.
use super::support::{DEADLINE, Session, applications, begin, refresh, row, tool, within};
use anyhow::{Context, Result};
use app_api::{
    applications::Execute,
    model::{ApplicationPage, OperationStatus as Status, PlacementStatus},
    params::{ApplicationAction as Action, ExecuteParams},
    refusals::NotBegun,
};
use serde_json::{Value, json};
use shelllist_daemon_core::socket::Refused;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use zbus::OwnedObjectPath;

const PATH: &str = "/org/freedesktop/systemd1/unit/owned";
type Unit = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);
#[derive(Clone)]
struct Manager {
    // Whether the service is already running when the daemon lists units.
    listed: Arc<AtomicBool>,
    // Bus names of daemon connections that subscribed to or listed units.
    subscribers: Arc<std::sync::Mutex<Vec<String>>>,
    listings: Arc<std::sync::Mutex<Vec<String>>>,
}
impl Default for Manager {
    fn default() -> Self {
        Self {
            listed: Arc::new(AtomicBool::new(true)),
            subscribers: Arc::default(),
            listings: Arc::default(),
        }
    }
}
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn subscribe(&self, #[zbus(header)] header: zbus::message::Header<'_>) {
        self.subscribers
            .lock()
            .unwrap()
            .push(header.sender().map(ToString::to_string).unwrap_or_default());
    }
    fn get_unit(&self, _name: &str) -> OwnedObjectPath {
        PATH.try_into().unwrap()
    }
    fn list_units(&self, #[zbus(header)] header: zbus::message::Header<'_>) -> Vec<Unit> {
        self.listings
            .lock()
            .unwrap()
            .push(header.sender().map(ToString::to_string).unwrap_or_default());
        if !self.listed.load(Ordering::SeqCst) {
            return Vec::new();
        }
        vec![(
            "app-ok@123.service".into(),
            "fixture".into(),
            "loaded".into(),
            "active".into(),
            "running".into(),
            String::new(),
            PATH.try_into().unwrap(),
            0,
            String::new(),
            "/".try_into().unwrap(),
        )]
    }
}
struct Service {
    pid: u32,
    mode: Arc<AtomicUsize>,
    pid_reads: Arc<AtomicUsize>,
}
#[zbus::interface(name = "org.freedesktop.systemd1.Service")]
impl Service {
    #[zbus(property, name = "MainPID")]
    fn main_pid(&self) -> u32 {
        let read = self.pid_reads.fetch_add(1, Ordering::SeqCst);
        match self.mode.load(Ordering::SeqCst) {
            1 => 0,
            7 if read % 2 == 1 => 0,
            _ => self.pid,
        }
    }
    #[zbus(property, name = "ExecMainPID")]
    fn exec_main_pid(&self) -> u32 {
        self.pid
    }
}
struct UnitState {
    mode: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
    pid_reads: Arc<AtomicUsize>,
}
#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl UnitState {
    #[zbus(property)]
    fn active_state(&self) -> &str {
        if self.mode.load(Ordering::SeqCst) == 2 {
            "inactive"
        } else {
            "active"
        }
    }
    #[zbus(property, name = "InvocationID")]
    fn invocation_id(&self) -> Vec<u8> {
        let read = self.reads.fetch_add(1, Ordering::SeqCst);
        match self.mode.load(Ordering::SeqCst) {
            3 => vec![(read % 250 + 1) as u8; 16],
            4 => vec![0; 16],
            5 => vec![1; 15],
            6 => vec![1; 17],
            // Restart during the confirming PID read, without changing the PID.
            8 => vec![(self.pid_reads.load(Ordering::SeqCst) / 2 % 250 + 1) as u8; 16],
            _ => vec![1; 16],
        }
    }
}
async fn manager(
    session: &Session,
    pid: u32,
    mode: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
) -> Result<zbus::Connection> {
    manager_with(session, pid, mode, reads, Manager::default()).await
}
async fn manager_with(
    session: &Session,
    pid: u32,
    mode: Arc<AtomicUsize>,
    reads: Arc<AtomicUsize>,
    units: Manager,
) -> Result<zbus::Connection> {
    let connection = session.other_connection().await?;
    let pid_reads = Arc::default();
    connection
        .object_server()
        .at("/org/freedesktop/systemd1", units)
        .await?;
    connection
        .object_server()
        .at(
            PATH,
            Service {
                pid,
                mode: mode.clone(),
                pid_reads: Arc::clone(&pid_reads),
            },
        )
        .await?;
    connection
        .object_server()
        .at(
            PATH,
            UnitState {
                mode,
                reads,
                pid_reads,
            },
        )
        .await?;
    connection.request_name("org.freedesktop.systemd1").await?;
    Ok(connection)
}
fn window(address: &str, pid: u32) -> Value {
    json!({"address":address,"class":"chrome-play.example.test__-Default","initialClass":"chrome-play.example.test__-Default","pid":pid,"workspace":{"id":9,"name":"9"}})
}
fn group(page: &ApplicationPage) -> Option<usize> {
    let mut rows = page.applications.iter();
    let group = rows.find(|it| it.identity.kind == "window-group")?;
    Some(group.runtime.running_count)
}
async fn wait_owned(session: &Session, count: usize) -> Result<()> {
    let mut peer = session.peer().await?;
    let owned = within(async || {
        let page = applications(&mut peer).await?;
        let app = row(&page, "ok.desktop")?;
        Ok((app.runtime.running_count == count).then_some(()))
    });
    owned.await.context("ownership did not reconcile")
}

#[tokio::test]
async fn generated_wayland_identity_is_grouped_placed_and_recovered_after_daemon_restart()
-> Result<()> {
    let mut session = Session::start(true).await?;
    let mut app = tokio::process::Command::new(tool("sleep")?)
        .arg("60")
        .kill_on_drop(true)
        .spawn()?;
    let pid = app.id().context("app pid")?;
    let _manager = manager(&session, pid, Arc::new(AtomicUsize::new(0)), Arc::default()).await?;
    let mut peer = session.peer().await?;
    let launch = ExecuteParams {
        workspace_id: Some("4".into()),
        ..ExecuteParams::of("ok.desktop", Action::Launch)
    };
    let mut begun = begin(&mut peer, &launch).await?;
    begun.handed_over().await?;
    session
        .compositor
        .set(&json!([window("0x700", pid)]).to_string());
    let placement = begun.until(Status::Completed).await?.placement;
    let placement = placement.context("a placement")?;
    assert_eq!(placement.status, PlacementStatus::Placed);
    wait_owned(&session, 1).await?;
    assert_eq!(group(&applications(&mut peer).await?), None);
    session.restart().await?;
    wait_owned(&session, 1).await?;
    // A different browser process with the very same generated class stays out.
    session
        .compositor
        .set(&json!([window("0x700", pid), window("0x800", std::process::id())]).to_string());
    let mut peer = session.peer().await?;
    refresh(&mut peer).await?;
    assert_eq!(group(&applications(&mut peer).await?), Some(1));
    // Losing the manager after recovery must not erase a still-live identity.
    drop(_manager);
    for action in [Action::Activate, Action::Close] {
        // Reconciliation can advance the revision between these requests. Only
        // retry a rejected stale request, never an accepted operation or other error.
        let asked = within(async || {
            let params = ExecuteParams {
                expected_revision: Some(applications(&mut peer).await?.revision),
                ..ExecuteParams::of("ok.desktop", action)
            };
            let mut asked = peer.ask::<Execute>(&params).await?;
            match asked.answer().await? {
                Ok(accepted) => {
                    assert_eq!(accepted.status, Status::Accepted);
                    Ok(Some(asked))
                }
                Err(refused) => {
                    assert_eq!(refused, Refused::Said(NotBegun::Changed));
                    Ok(None)
                }
            }
        });
        let asked = asked.await.context("application state did not settle")?;
        let over = asked.then().until(|now| now.status.is_over()).await?;
        assert_eq!(over.status, Status::Completed, "{over:?}");
    }
    let commands = session.compositor.commands();
    assert!(
        commands
            .iter()
            .any(|c| c.contains("hl.dsp.window.close") && c.contains("0x700"))
    );
    assert!(
        !commands
            .iter()
            .any(|c| c.contains("hl.dsp.window.") && c.contains("0x800"))
    );
    app.kill().await?;
    session
        .compositor
        .set(&json!([window("0x800", std::process::id())]).to_string());
    refresh(&mut peer).await?;
    let exited = within(async || {
        let page = applications(&mut peer).await?;
        let app = row(&page, "ok.desktop")?;
        Ok((!app.runtime.running).then_some(()))
    });
    exited.await.context("exited process retained ownership")?;
    session.shutdown().await
}

#[tokio::test]
async fn an_immediate_restart_shuts_down_cleanly() -> Result<()> {
    let mut session = Session::start(true).await?;
    for _ in 0..12 {
        // No sleeps or recovery barrier: readiness must imply that termination
        // is handled gracefully, including database flush on every shutdown.
        session.restart().await?;
    }
    session.shutdown().await
}

#[tokio::test]
async fn restart_recovery_rejects_stale_unstable_and_malformed_unit_identity() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut app = tokio::process::Command::new(tool("sleep")?)
        .arg("120")
        .kill_on_drop(true)
        .spawn()?;
    let pid = app.id().unwrap();
    let mode = Arc::new(AtomicUsize::new(8));
    let reads = Arc::new(AtomicUsize::new(0));
    let _manager = manager(&session, pid, mode.clone(), reads.clone()).await?;
    session
        .compositor
        .set(&json!([window("0x900", pid)]).to_string());
    for invalid in [8, 1, 2, 3, 4, 5, 6, 7] {
        mode.store(invalid, Ordering::SeqCst);
        session.restart().await?;
        let before = reads.load(Ordering::SeqCst);
        let mut peer = session.peer().await?;
        let attempts = within(async || {
            // Two reconciliation attempts avoid racing the tail of a read.
            let page = applications(&mut peer).await?;
            let owned = row(&page, "ok.desktop")?.runtime.running_count;
            assert_eq!(owned, 0, "invalid identity mode {invalid}");
            Ok((reads.load(Ordering::SeqCst) >= before + 4).then_some(()))
        });
        attempts.await.context("no recovery attempts")?;
    }
    mode.store(0, Ordering::SeqCst);
    wait_owned(&session, 1).await?;
    app.kill().await?;
    session.shutdown().await
}

#[tokio::test]
async fn started_service_job_is_claimed_without_waiting_for_a_full_listing() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut app = tokio::process::Command::new(tool("sleep")?)
        .arg("60")
        .kill_on_drop(true)
        .spawn()?;
    let pid = app.id().context("app pid")?;
    let units = Manager {
        listed: Arc::new(AtomicBool::new(false)),
        subscribers: Arc::default(),
        listings: Arc::default(),
    };
    let connection = manager_with(
        &session,
        pid,
        Arc::new(AtomicUsize::new(0)),
        Arc::default(),
        units.clone(),
    )
    .await?;
    // The user manager exists before the daemon subscribes, as in a session.
    session.restart().await?;
    session
        .compositor
        .set(&json!([window("0x900", pid)]).to_string());
    // Only the restarted daemon can subscribe: the first one started before
    // the manager existed and polls instead. Wait for its initial listing.
    let daemon = tokio::time::timeout(DEADLINE, async {
        loop {
            let subscribed = units.subscribers.lock().unwrap().first().cloned();
            if let Some(sender) = subscribed
                && units.listings.lock().unwrap().contains(&sender)
            {
                return sender;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .context("initial listing")?;
    wait_owned(&session, 0).await?;
    // The service starts after the full listing; only its job signal reports it.
    units.listed.store(true, Ordering::SeqCst);
    connection
        .emit_signal(
            None::<&str>,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            "JobRemoved",
            &(
                1_u32,
                OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1")?,
                "app-ok@123.service",
                "done",
            ),
        )
        .await?;
    wait_owned(&session, 1).await?;
    let listings = units.listings.lock().unwrap().clone();
    assert_eq!(
        listings.iter().filter(|sender| **sender == daemon).count(),
        1
    );
    app.kill().await?;
    session.shutdown().await
}
