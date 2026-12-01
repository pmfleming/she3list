use crate::{clean, model::*, scan, state};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const API: shelllist_daemon_core::ApiIdentity =
    shelllist_daemon_core::ApiIdentity::new("storage-api", 1);
pub const ENDPOINT: shelllist_daemon_core::DaemonEndpoint =
    shelllist_daemon_core::DaemonEndpoint::new(
        "storage-daemon",
        "org.laufan.StorageDaemon",
        "/org/laufan/StorageDaemon",
        "org.laufan.StorageDaemon1",
    );

struct View {
    snapshot: Option<Snapshot>,
    policy: Policy,
    history: Vec<Run>,
    // Caches a stopped cleanup left partially deleted; the next cleanup,
    // manual or at shutdown, finishes them first.
    interrupted: Vec<Interrupted>,
    busy: String,
    error: String,
}
pub struct Service {
    config: Config,
    view: Mutex<View>,
    cancel: AtomicBool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    revision: String,
}
impl Service {
    pub fn new(config: Config) -> Result<Arc<Self>> {
        config.validate()?;
        // Unreadable state starts from defaults instead of stopping the
        // daemon; only while holding the lock is it also set aside.
        let guard = state::try_lock(&config)?;
        let access = if guard.is_some() {
            state::Access::Locked
        } else {
            state::Access::Shared
        };
        let mut interrupted = vec![];
        if guard.is_some() {
            interrupted = state::interrupted(&config).unwrap_or_default();
            // A checkpoint that cannot be recorded yet (full disk) stays for
            // the next attempt; it must not keep the daemon from starting.
            if let Err(error) = state::recover(&config) {
                eprintln!("storage-daemon: interrupted cleanup not recovered: {error:#}");
            }
        }
        let directory = state::directory(&config);
        let view = View {
            snapshot: state::read(&directory.join("snapshot.json"), access)
                .ok()
                .flatten(),
            policy: state::policy(&config, access),
            history: state::read(&directory.join("history.json"), access)
                .ok()
                .flatten()
                .unwrap_or_default(),
            interrupted,
            busy: String::new(),
            error: String::new(),
        };
        drop(guard);
        Ok(Arc::new(Self {
            config,
            view: Mutex::new(view),
            cancel: AtomicBool::new(false),
        }))
    }
    pub fn busy(&self) -> bool {
        !self.view.lock().unwrap().busy.is_empty()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn dispatch(self: &Arc<Self>, method: &str, params: Value) -> Result<Value> {
        let mut view = self.view.lock().unwrap();
        match method {
            "storage.getState" => {
                serde_json::from_value::<Empty>(params)?;
                let mut busy = view.busy.clone();
                if busy.is_empty() {
                    if let Some(_lock) = state::try_lock(&self.config)? {
                        if let Err(error) = state::recover(&self.config) {
                            eprintln!(
                                "storage-daemon: interrupted cleanup not recovered: {error:#}"
                            );
                        }
                        let directory = state::directory(&self.config);
                        let locked = state::Access::Locked;
                        view.snapshot = state::read(&directory.join("snapshot.json"), locked)
                            .ok()
                            .flatten();
                        view.policy = state::policy(&self.config, locked);
                        view.history = state::read(&directory.join("history.json"), locked)
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        view.interrupted = state::interrupted(&self.config).unwrap_or_default();
                    } else {
                        busy = "external inventory or cleanup".into();
                    }
                }
                // What the armed shutdown cleanup would select right now. It
                // differs from the manual preview: ages are current and
                // scan-time activity is rechecked at shutdown instead.
                let shutdown_preview = view
                    .snapshot
                    .as_ref()
                    .filter(|_| view.policy.shutdown_enabled)
                    .map(|snapshot| {
                        let planned = replan(snapshot, &view.policy, now(), true);
                        let eligible = planned.candidates.iter().filter(|c| c.eligible);
                        json!({"bytes": eligible.clone().map(|c| c.bytes).sum::<u64>(),
                            "candidates": eligible.count()})
                    });
                Ok(
                    json!({"snapshot": view.snapshot, "policy": view.policy, "history": view.history,
                    "busy": busy, "error": view.error, "shutdown_preview": shutdown_preview,
                    "interrupted": view.interrupted}),
                )
            }
            "storage.cancel" => {
                serde_json::from_value::<Empty>(params)?;
                self.cancel();
                Ok(json!({"cancelling": !view.busy.is_empty()}))
            }
            "storage.setPolicy" => {
                ensure!(view.busy.is_empty(), "Storage operation is running");
                let policy = Policy::from_request(params)?;
                let _lock = state::lock(&self.config)?;
                if policy == state::policy(&self.config, state::Access::Locked) {
                    return Ok(json!({"policy": policy}));
                }
                state::save(&state::directory(&self.config).join("policy.json"), &policy)?;
                view.policy = policy;
                // Keep measured identities for shutdown, but require the UI to
                // acknowledge a newly planned revision before manual cleanup.
                let path = state::directory(&self.config).join("snapshot.json");
                view.snapshot = state::read(&path, state::Access::Locked).ok().flatten();
                let policy = view.policy.clone();
                if let Some(snapshot) = &mut view.snapshot {
                    snapshot.revision = revision();
                    plan(snapshot, &policy, now());
                    state::save(&path, snapshot)?;
                }
                Ok(json!({"policy": view.policy}))
            }
            "storage.scan" | "storage.clean" => {
                ensure!(view.busy.is_empty(), "Storage operation is running");
                let cleanup = method == "storage.clean";
                if cleanup {
                    let selection: Selection = serde_json::from_value(params)?;
                    ensure!(
                        view.snapshot
                            .as_ref()
                            .is_some_and(|s| s.revision == selection.revision),
                        "Preview changed; scan and review again"
                    );
                } else {
                    serde_json::from_value::<Empty>(params)?;
                }
                let guard = state::try_lock(&self.config)?.ok_or_else(|| {
                    anyhow::anyhow!("Another storage inventory or cleanup is running")
                })?;
                self.cancel.store(false, Ordering::Relaxed);
                view.busy = if cleanup { "cleanup" } else { "scan" }.into();
                view.error.clear();
                let snapshot = view.snapshot.clone();
                let policy = view.policy.clone();
                let service = Arc::clone(self);
                tokio::task::spawn_blocking(move || {
                    let _guard = guard;
                    let mut finished = None;
                    let result = (|| -> Result<Snapshot> {
                        if cleanup {
                            finished = Some(clean::clean_locked(
                                &service.config,
                                &policy,
                                &snapshot.unwrap(),
                                "manual",
                                &service.cancel,
                                300,
                                now(),
                            )?);
                        }
                        let snapshot = scan::scan(&service.config, &policy, &service.cancel)?;
                        state::save(
                            &state::directory(&service.config).join("snapshot.json"),
                            &snapshot,
                        )?;
                        Ok(snapshot)
                    })();
                    let mut view = service.view.lock().unwrap();
                    match result {
                        Ok(snapshot) => view.snapshot = Some(snapshot),
                        Err(error) => view.error = format!("{error:#}"),
                    }
                    match state::read(
                        &state::directory(&service.config).join("history.json"),
                        state::Access::Locked,
                    ) {
                        Ok(Some(history)) => view.history = history,
                        Err(error) => view.error = format!("History unavailable: {error:#}"),
                        _ => {}
                    }
                    // The cleanup itself succeeded; only its history row is
                    // missing (full disk). Show it rather than lose it.
                    if let Some(run) = finished
                        && !view.history.iter().any(|h| h.id == run.id)
                    {
                        view.history.insert(0, run);
                        if view.error.is_empty() {
                            view.error = "Cleanup finished, but its history was not saved".into();
                        }
                    }
                    view.busy.clear();
                });
                Ok(json!({"accepted": true}))
            }
            _ => anyhow::bail!("Unsupported method: {method}"),
        }
    }
}

struct Bus {
    boundary: shelllist_daemon_tokio::ServiceBoundary,
    service: Arc<Service>,
}
#[zbus::interface(name = "org.laufan.StorageDaemon1")]
impl Bus {
    async fn call(
        &self,
        method: &str,
        params_json: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> String {
        use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};
        let policy = match method {
            "storage.getState" => {
                MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "storage")
            }
            "storage.scan" | "storage.clean" | "storage.setPolicy" | "storage.cancel" => {
                MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "storage")
            }
            _ => {
                return shelllist_daemon_core::error(
                    API,
                    shelllist_daemon_core::ApiError::new("unsupported-method", method),
                )
                .to_string();
            }
        };
        let admitted = match self.boundary.call_policy(
            header.sender().map(|s| s.as_str()),
            method,
            params_json,
            policy,
        ) {
            Ok(admitted) => admitted,
            Err(error) => return error,
        };
        let service = self.service.clone();
        let method = method.to_owned();
        let params_json = params_json.to_owned();
        admitted
            .run(async move {
                let result = serde_json::from_str(&params_json)
                    .map_err(anyhow::Error::from)
                    .and_then(|params| service.dispatch(&method, params));
                match result {
                    Ok(data) => shelllist_daemon_core::success(API, data),
                    Err(error) => shelllist_daemon_core::error(
                        API,
                        shelllist_daemon_core::ApiError::new("storage-error", format!("{error:#}")),
                    ),
                }
            })
            .await
    }
    // Inventory is polled only while the surface is open. No idle scan or
    // unbounded subscription lives beyond its UI owner.
    async fn subscribe(&self, _streams: Vec<String>) -> String {
        shelllist_daemon_core::error(
            API,
            shelllist_daemon_core::ApiError::new("unsupported-stream", "Use storage.getState"),
        )
        .to_string()
    }
    async fn cancel(&self, _request_id: &str) -> String {
        shelllist_daemon_core::error(
            API,
            shelllist_daemon_core::ApiError::new(
                "request-not-found",
                "Use storage.cancel for the shared storage operation",
            ),
        )
        .to_string()
    }
    #[zbus(signal)]
    async fn event(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        stream: &str,
        payload: &str,
    ) -> zbus::Result<()>;
}
pub async fn serve(config: Config) -> Result<()> {
    let service = Service::new(config)?;
    let _connection = zbus::connection::Builder::session()
        .name("org.laufan.StorageDaemon")
        .serve_at(
            "/org/laufan/StorageDaemon",
            Bus {
                boundary: shelllist_daemon_tokio::ServiceBoundary::with_limits(
                    API,
                    16,
                    4,
                    65536,
                    16 * 1024 * 1024,
                ),
                service: service.clone(),
            },
        )
        .build()
        .await?;
    shelllist_daemon_tokio::wait_for_shutdown().await?;
    service.cancel();
    while service.busy() {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(())
}
