//! Process ownership and failure isolation on a private D-Bus and private runtime.
use anyhow::{Context, Result, ensure};
#[path = "session/power.rs"]
mod power;
mod support;
use bar_api::power::{PowerDaemon, Snapshot};
use std::{path::Path, process::Stdio, time::Duration};
use support::{Session, no};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

struct Timedate;

#[zbus::interface(name = "org.freedesktop.timedate1")]
impl Timedate {
    #[zbus(property)]
    fn timezone(&self) -> &str {
        "Etc/UTC"
    }
}

/// A daemon that still has its name on the bus, and lines of JSON behind it.
impl Session {
    async fn ready(&self, bus: &str) -> Result<()> {
        let proxy = zbus::Proxy::new(
            &self.connection,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .await?;
        timeout(Duration::from_secs(20), async {
            loop {
                if proxy.call::<_, _, bool>("NameHasOwner", &(bus,)).await? {
                    return Ok::<_, anyhow::Error>(());
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await??;
        Ok(())
    }
    async fn snapshot(&self, bus: &str) -> Result<serde_json::Value> {
        let proxy = zbus::Proxy::new(
            &self.connection,
            bus,
            "/org/laufan/BarDaemon",
            "org.laufan.BarDaemon2",
        )
        .await?;
        // Type=dbus readiness precedes interface export by a few awaits.
        timeout(Duration::from_secs(20), async {
            loop {
                if let Ok(reply) = proxy
                    .call::<_, _, String>("Call", &("bar.snapshot", "{}"))
                    .await
                {
                    return Ok::<_, anyhow::Error>(serde_json::from_str(&reply)?);
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await?
    }
}

fn assert_no_audio_controller(process: &Child) -> Result<()> {
    let pid = process.id().context("running process")?;
    for thread in std::fs::read_dir(format!("/proc/{pid}/task"))? {
        let name = std::fs::read_to_string(thread?.path().join("comm"))?;
        ensure!(
            !name.starts_with("bar-pipewire"),
            "foreign process started an audio controller: {name}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn notification_startup_failure_leaves_bar_available() -> Result<()> {
    let session = Session::new().await?;
    session
        .connection
        .request_name("org.freedesktop.Notifications")
        .await?;
    let mut failed = session.start(Path::new(env!("CARGO_BIN_EXE_notification-daemon")))?;
    ensure!(
        !timeout(Duration::from_secs(20), failed.wait())
            .await??
            .success()
    );
    let mut bar = session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))?;
    session.ready("org.laufan.BarStatusDaemon").await?;
    let snapshot = session.snapshot("org.laufan.BarStatusDaemon").await?;
    ensure!(snapshot["ok"] == true, "{snapshot}");
    ensure!(snapshot["data"]["snapshot"].get("notifications").is_none());
    ensure!(
        !session
            .root
            .path()
            .join("state/bar-daemon/notifications-turso-v2.db")
            .exists()
    );
    bar.kill().await?;
    Ok(())
}

#[tokio::test]
async fn power_remains_available_after_notification_owner_dies() -> Result<()> {
    let session = Session::new().await?;
    let mut notifications = session.start(Path::new(env!("CARGO_BIN_EXE_notification-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    session.ready("org.laufan.BarNotificationDaemon").await?;
    let mut panel = session.peer(PowerDaemon).await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_no_audio_controller(&power)?;
    ensure!(!session.root.path().join("state/bar-daemon/agenda").exists());
    notifications.kill().await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(
        power.try_wait()?.is_none(),
        "power stopped with notifications"
    );
    power.kill().await?;
    Ok(())
}

#[tokio::test]
async fn compositor_owner_rejects_foreign_calls_and_its_death_leaves_power_available() -> Result<()>
{
    let session = Session::new().await?;
    let mut compositor = session.start(Path::new(env!("CARGO_BIN_EXE_compositor-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    session.ready("org.laufan.BarCompositorDaemon").await?;
    let mut panel = session.peer(PowerDaemon).await?;
    let state = session.snapshot("org.laufan.BarCompositorDaemon").await?;
    ensure!(
        state["data"]["snapshot"]
            .as_object()
            .context("compositor snapshot")?
            .len()
            == 4
    );
    let proxy = zbus::Proxy::new(
        &session.connection,
        "org.laufan.BarCompositorDaemon",
        "/org/laufan/BarDaemon",
        "org.laufan.BarDaemon2",
    )
    .await?;
    let reply: String = proxy
        .call("Call", &("media.operation", "{\"operation\":\"pause\"}"))
        .await?;
    ensure!(serde_json::from_str::<serde_json::Value>(&reply)?["ok"] == false);
    let reply: String = proxy.call("Subscribe", &(vec!["audio.changed"],)).await?;
    ensure!(serde_json::from_str::<serde_json::Value>(&reply)?["ok"] == false);
    compositor.kill().await?;
    panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(power.try_wait()?.is_none());
    power.kill().await?;
    Ok(())
}

#[tokio::test]
async fn activity_restarts_without_resetting_power_or_bar() -> Result<()> {
    let session = Session::new().await?;
    // Agenda requires a verified system timezone; the private bus has no host timedated.
    session
        .connection
        .object_server()
        .at("/org/freedesktop/timedate1", Timedate)
        .await?;
    session
        .connection
        .request_name("org.freedesktop.timedate1")
        .await?;
    let mut bar = session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))?;
    let mut power = session.start(Path::new(env!("CARGO_BIN_EXE_power-daemon")))?;
    session.ready("org.laufan.BarStatusDaemon").await?;
    session.snapshot("org.laufan.BarStatusDaemon").await?;
    let mut panel = session.peer(PowerDaemon).await?;
    let before = panel.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_no_audio_controller(&power)?;
    ensure!(!session.root.path().join("state/bar-daemon/agenda").exists());
    let mut activity = session.start(Path::new(env!("CARGO_BIN_EXE_activity-daemon")))?;
    session.ready("org.laufan.BarActivityDaemon").await?;
    let initial = timeout(Duration::from_secs(20), async {
        loop {
            let snapshot = session.snapshot("org.laufan.BarActivityDaemon").await?;
            if snapshot["data"]["snapshot"]["timezone"]["available"] == true {
                return Ok::<_, anyhow::Error>(snapshot);
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    assert_no_audio_controller(&activity)?;
    ensure!(
        initial["data"]["snapshot"]
            .as_object()
            .context("activity snapshot")?
            .len()
            == 2
    );
    let proxy = zbus::Proxy::new(
        &session.connection,
        "org.laufan.BarActivityDaemon",
        "/org/laufan/BarDaemon",
        "org.laufan.BarDaemon2",
    )
    .await?;
    let list: String = proxy.call("Call", &("agenda.list", "{}")).await?;
    ensure!(
        serde_json::from_str::<serde_json::Value>(&list)?["ok"] == true,
        "{list}"
    );
    activity.kill().await?;
    let mut replacement = session.start(Path::new(env!("CARGO_BIN_EXE_activity-daemon")))?;
    session.ready("org.laufan.BarActivityDaemon").await?;
    let restarted = session.snapshot("org.laufan.BarActivityDaemon").await?;
    ensure!(
        restarted["data"]["snapshot"]["activity"]["_publication"]["epoch"]
            != initial["data"]["snapshot"]["activity"]["_publication"]["epoch"]
    );
    let after = panel.call::<Snapshot>(&()).await?.map_err(no)?;
    ensure!(after.battery.publication.epoch == before.battery.publication.epoch);
    ensure!(bar.try_wait()?.is_none() && power.try_wait()?.is_none());
    replacement.kill().await?;
    power.kill().await?;
    bar.kill().await?;
    Ok(())
}

// A store that cannot be opened must not crash-loop the only notification
// server (swaync is a declared conflict): the daemon starts with in-memory
// history, advertises readiness only once that engine is initialized, says
// why history is unavailable, and leaves the unopenable path untouched.
#[tokio::test]
async fn failed_notification_store_starts_degraded_and_says_why() -> Result<()> {
    let session = Session::new().await?;
    let store = session
        .root
        .path()
        .join("state/bar-daemon/notifications-turso-v2.db");
    std::fs::create_dir_all(&store)?;
    let mut process = session.start(Path::new(env!("CARGO_BIN_EXE_notification-daemon")))?;
    session.ready("org.freedesktop.Notifications").await?;
    let snapshot = session.snapshot("org.laufan.BarNotificationDaemon").await?;
    let error = snapshot["data"]["snapshot"]["notifications"]["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    ensure!(
        error.contains("history is unavailable"),
        "degraded startup must explain itself: {snapshot}"
    );
    ensure!(
        process.try_wait()?.is_none(),
        "the daemon stays up without history"
    );
    ensure!(store.is_dir(), "the unopenable store is left untouched");
    process.start_kill()?;
    let _ = process.wait().await;
    Ok(())
}

#[tokio::test]
async fn legal_large_search_catalog_traverses_socket_and_stdio_bridge() -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let session = Session::new().await?;
    let mut bar = session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))?;
    session.ready("org.laufan.BarStatusDaemon").await?;
    session.snapshot("org.laufan.BarStatusDaemon").await?;
    let items: Vec<_> = (0..12_000)
        .map(|i| serde_json::json!({"key":format!("item-{i}"), "title":"a".repeat(80)}))
        .collect();
    let request = serde_json::json!({"op":"call", "id":"bulk", "method":"search.catalog", "params":{"owner":"large", "revision":1,"items":items}}).to_string()+"\n";
    ensure!(request.len() > 1024 * 1024);
    // Wait for the actual socket listener, not just the public D-Bus name.
    let stream = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(s) =
                tokio::net::UnixStream::connect(session.root.path().join("run/bar-daemon.sock"))
                    .await
            {
                return s;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let (read, mut write) = stream.into_split();
    write.write_all(request.as_bytes()).await?;
    let mut line = String::new();
    timeout(
        Duration::from_secs(15),
        BufReader::new(read).read_line(&mut line),
    )
    .await??;
    ensure!(
        serde_json::from_str::<serde_json::Value>(&line)?["response"]["ok"] == true,
        "{line}"
    );
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_bar-daemon"))
        .arg("client")
        .env("DBUS_SESSION_BUS_ADDRESS", &session.address)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    bridge
        .stdin
        .take()
        .context("bridge stdin")?
        .write_all(request.as_bytes())
        .await?;
    let mut records = BufReader::new(bridge.stdout.take().context("bridge stdout")?).lines();
    timeout(Duration::from_secs(15), async {
        loop {
            let line = records.next_line().await?.context("bridge reply")?;
            let value: serde_json::Value = serde_json::from_str(&line)?;
            if value["id"] == "bulk" {
                ensure!(value["response"]["ok"] == true, "{value}");
                return Ok::<_, anyhow::Error>(());
            }
        }
    })
    .await??;
    let _ = bridge.kill().await;
    bar.kill().await?;
    Ok(())
}
