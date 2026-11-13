//! Unprivileged session endpoint. Callers cannot run commands: the only effect
//! route, `updates.runAction`, asks systemd to start fixed, polkit-authorized units.
use crate::{api, notification::NotificationService, state::StateStore, updates};
use anyhow::{Context, Result, ensure};
use tokio::sync::Semaphore;
use zbus::{connection, object_server::SignalEmitter};

pub const BUS: &str = "org.laufan.UpdateDaemon";
pub const PATH: &str = "/org/laufan/UpdateDaemon";
pub const INTERFACE: &str = "org.laufan.UpdateDaemon1";

/// Requests run concurrently up to `slots`; up to `QUEUE` more wait for a slot
/// inside the same deadline instead of failing immediately. A burst of panel
/// refreshes (one per published change) used to see "busy" errors past 8.
const QUEUE: usize = 32;
/// Must stay below the 6 s client timeout in `client.rs`, so callers get a
/// structured reply rather than a transport timeout.
const DEADLINE: std::time::Duration = std::time::Duration::from_millis(5500);

pub struct Service {
    state: StateStore,
    slots: Semaphore,
    queue: Semaphore,
}

impl Service {
    pub fn new(state: StateStore, slots: usize) -> Self {
        Self {
            state,
            slots: Semaphore::new(slots),
            queue: Semaphore::new(slots + QUEUE),
        }
    }
}

#[zbus::interface(name = "org.laufan.UpdateDaemon1")]
impl Service {
    async fn call(&self, method: &str, params: &str) -> String {
        let error = |message: &str| api::error("update-service-error", message).to_string();
        if params.len() > 64 * 1024 || method.len() > 128 {
            return error("Update request exceeds size limit");
        }
        let Ok(_admitted) = self.queue.try_acquire() else {
            return error("Update service is busy");
        };
        let value = match serde_json::from_str(params) {
            Ok(value) => value,
            Err(_) => return error("Invalid update request JSON"),
        };
        match tokio::time::timeout(DEADLINE, async {
            let Ok(_permit) = self.slots.acquire().await else {
                return api::error("update-service-error", "Update service is stopping");
            };
            if method == "updates.refresh" {
                if serde_json::from_value::<shelllist_update_status::api::EmptyQuery>(value)
                    .is_err()
                {
                    return api::error("validation-error", "Refresh takes no parameters");
                }
                match updates::refresh_default(&self.state).await {
                    Ok(value) => api::success(serde_json::json!({"updates":value})),
                    Err(error) => api::error("updates-error", error.to_string()),
                }
            } else {
                api::dispatch(method, value).await
            }
        })
        .await
        {
            Ok(reply) => reply.to_string(),
            Err(_) => error("Update request timed out"),
        }
    }

    async fn open(&self, run_id: &str, activation_token: &str) -> zbus::fdo::Result<()> {
        let _admitted = self
            .queue
            .try_acquire()
            .map_err(|_| zbus::fdo::Error::LimitsExceeded("Update service is busy".into()))?;
        tokio::time::timeout(DEADLINE, async {
            let _permit = self.slots.acquire().await?;
            updates::open(run_id, Some(activation_token)).await
        })
        .await
        .map_err(|_| zbus::fdo::Error::Failed("Updates launcher timed out".into()))?
        .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, state_json: &str) -> zbus::Result<()>;
}

pub async fn serve() -> Result<()> {
    ensure!(
        !rustix::process::geteuid().is_root(),
        "The update session service must run as a user"
    );
    let state = StateStore::default();
    let mut events = state.subscribe();
    let connection = connection::Builder::session()?
        .name(BUS)?
        .serve_at(PATH, Service::new(state.clone(), 8))?
        .build()
        .await?;
    let emitter = SignalEmitter::new(&connection, PATH)?;
    let notifications = NotificationService::new(true, move |key, run, incoming| {
        Box::pin(async move {
            let connection = zbus::Connection::session().await?;
            let proxy = zbus::Proxy::new(
                &connection,
                "org.laufan.BarNotificationDaemon",
                "/org/laufan/BarDaemon",
                "org.laufan.BarNotificationInternal1",
            )
            .await?;
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                proxy.call::<_, _, ()>(
                    "NotifyUpdateOnce",
                    &(key, run, serde_json::to_string(&incoming)?),
                ),
            )
            .await
            .context("Notification delivery timed out")??;
            Ok(())
        })
    });
    let forward = async {
        loop {
            let value = match events.recv().await {
                Ok(event) => event.data,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    serde_json::json!(state.snapshot().await)
                }
                Err(_) => return Ok::<_, anyhow::Error>(()),
            };
            Service::changed(&emitter, &value.to_string()).await?;
        }
    };
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = updates::monitor(state.clone(), notifications) => anyhow::bail!("Update monitor exited"),
        result = forward => result?,
        _ = tokio::signal::ctrl_c() => {},
        _ = terminate.recv() => {},
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        BUS, INTERFACE, PATH, QUEUE, Service, SignalEmitter, StateStore, connection, updates,
    };
    #[test]
    fn private_bus_api_boundary() {
        let root = tempfile::tempdir().unwrap();
        let result = std::process::Command::new("dbus-run-session")
            .arg(concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/test_support/dbus-session.conf"
            ))
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "service::tests::private_bus_api_child",
                "--nocapture",
            ])
            .env("UPDATE_API_TEST_CHILD", "1")
            .env(
                "BAR_DAEMON_UPDATE_STATE_DIR",
                root.path().join("absent-worker"),
            )
            .env("BAR_DAEMON_REBUILD_STATE_DIR", root.path().join("manual"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[tokio::test]
    async fn private_bus_api_child() {
        if std::env::var("UPDATE_API_TEST_CHILD").as_deref() != Ok("1") {
            return;
        }
        use futures::StreamExt;
        let connection = connection::Builder::session()
            .unwrap()
            .name(BUS)
            .unwrap()
            .serve_at(PATH, Service::new(StateStore::default(), 1))
            .unwrap()
            .build()
            .await
            .unwrap();
        let response = crate::client::call("apply-delayed", serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(response["error"]["code"], "unsupported-method");
        let response = crate::client::call("updates.refresh", serde_json::json!({"approve":true}))
            .await
            .unwrap();
        assert_eq!(response["error"]["code"], "validation-error");
        let (published, mut received) = tokio::sync::mpsc::channel(4);
        let watch = tokio::spawn(crate::client::watch(move |state| {
            let published = published.clone();
            async move {
                let _ = published.send(state).await;
            }
        }));
        let initial = tokio::time::timeout(std::time::Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!initial.available);
        let reader = zbus::Connection::session().await.unwrap();
        let proxy = zbus::Proxy::new(&reader, BUS, PATH, INTERFACE)
            .await
            .unwrap();
        let mut changes = proxy.receive_signal("Changed").await.unwrap();
        let emitter = SignalEmitter::new(&connection, PATH).unwrap();
        let changed = serde_json::to_string(&crate::model::UpdateState {
            available: true,
            ..Default::default()
        })
        .unwrap();
        Service::changed(&emitter, &changed).await.unwrap();
        let message = tokio::time::timeout(std::time::Duration::from_secs(2), changes.next())
            .await
            .unwrap()
            .unwrap();
        let data: String = message.body().deserialize().unwrap();
        assert_eq!(data, changed);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap()
                .available
        );
        drop(emitter);
        connection.release_name(BUS).await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), watch)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        assert!(
            crate::client::call("updates.refresh", serde_json::json!({}))
                .await
                .is_err()
        );
        // Real worker publication survives service replacement without JSON projections.
        let directory = updates::state_dir();
        use update_worker::job::{Job, Outcome, Phase, Status};
        let (held, mut job) = Status::start(&directory, &Job::Check(false))
            .unwrap()
            .unwrap();
        job.phase(Phase::Ready).unwrap();
        job.finish_report(Outcome::code(0)).unwrap();
        drop(held);
        std::fs::remove_dir_all(directory.join("history")).unwrap();
        std::fs::remove_dir_all(directory.join("jobs")).unwrap();
        let replacement = connection::Builder::session()
            .unwrap()
            .name(BUS)
            .unwrap()
            .serve_at(PATH, Service::new(StateStore::default(), 1))
            .unwrap()
            .build()
            .await
            .unwrap();
        let reply = crate::client::call("updates.queryHistory", serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["data"]["history"]["total"], 1);
        assert!(reply["data"]["history"]["error"].is_null(), "{reply}");
        let state = crate::client::refresh().await.unwrap();
        assert_eq!(state.jobs.len(), 1);
        assert_eq!(state.jobs[0].status, "completed");
        assert!(!directory.join("history").exists());
        assert!(!directory.join("jobs").exists());
        replacement.release_name(BUS).await.unwrap();
    }

    #[tokio::test]
    async fn session_api_has_no_effect_route_and_bounds_admission() {
        let service = Service::new(StateStore::default(), 1);
        for method in ["apply-delayed", "approve-current", "ai-tools.rollback"] {
            let response: serde_json::Value =
                serde_json::from_str(&service.call(method, "{}").await).unwrap();
            assert_eq!(response["error"]["code"], "unsupported-method");
        }
        // A request arriving while every slot is held waits instead of failing.
        let permit = service.slots.acquire().await.unwrap();
        let queued = service.call("updates.refresh", "{\"install\":true}");
        tokio::pin!(queued);
        assert!(futures::poll!(&mut queued).is_pending(), "queued, not busy");
        drop(permit);
        assert!(queued.await.contains("validation-error"));
        // Only a full queue is rejected outright.
        let full = service.queue.acquire_many(1 + QUEUE as u32).await.unwrap();
        assert!(service.call("updates.refresh", "{}").await.contains("busy"));
        drop(full);
        assert!(
            service
                .call("updates.refresh", &" ".repeat(65537))
                .await
                .contains("size limit")
        );
        assert!(
            service
                .call("updates.refresh", "{\"install\":true}")
                .await
                .contains("validation-error")
        );
    }
}
