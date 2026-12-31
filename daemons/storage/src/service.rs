use crate::{
    clean::{Cleanup, Owners},
    model::{Config, Interrupted, Policy, Run, Snapshot, Trigger, now, plan, replan, revision},
    scan,
    state::{self, Access, Activity},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use shelllist_daemon_core::{ApiError, ExecutionMode, MethodPolicy, Sensitivity};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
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

// What this daemon supports, so a client need not infer it from other keys.
// Names are only ever added.
const CAPABILITIES: [&str; 6] = [
    "owners",
    "agent-scratch",
    "auto",
    "units",
    "advisories",
    "observed",
];
// What the daemon shows from its persisted state.
struct Stored {
    snapshot: Option<Snapshot>,
    policy: Policy,
    history: Vec<Run>,
    // Caches a stopped cleanup left partially deleted; the next cleanup,
    // manual or at shutdown, finishes them first.
    interrupted: Vec<Interrupted>,
}
impl Stored {
    // Unreadable state reads as defaults; only with the lock is it also set
    // aside, an interrupted cleanup recovered and the interrupted caches read.
    fn read(config: &Config, access: Access) -> Self {
        let mut interrupted = vec![];
        if access == Access::Locked {
            interrupted = state::interrupted(config).unwrap_or_default();
            // A checkpoint that cannot be recorded yet (full disk) stays for
            // the next attempt; it must not keep the daemon from starting.
            if let Err(error) = state::recover(config) {
                eprintln!("storage-daemon: interrupted cleanup not recovered: {error:#}");
            }
        }
        Self {
            snapshot: state::snapshot(config, access),
            policy: state::policy(config, access),
            history: state::history(config, access),
            interrupted,
        }
    }
}
struct View {
    stored: Stored,
    busy: String,
    error: String,
}
pub struct Service {
    config: Config,
    view: Mutex<View>,
    cancel: AtomicBool,
    // The time ages and last use are judged against: now, except in tests.
    clock: fn() -> u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
// A manual cleanup request: the reviewed preview's revision and, optionally,
// the owners (candidate `project` paths) whose candidates alone it removes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    revision: String,
    #[serde(default)]
    owners: Option<Vec<PathBuf>>,
}
// No more owners than a snapshot can hold candidates.
const MAX_OWNERS: usize = 8192;
impl Selection {
    // What can be checked without the persisted state.
    fn validate(&self) -> Result<()> {
        if let Some(owners) = &self.owners {
            ensure!(!owners.is_empty(), "No owners named");
            ensure!(owners.len() <= MAX_OWNERS, "Too many owners");
        }
        Ok(())
    }
    // The persisted preview this request reviewed, read under the operation
    // lock: an external inventory may have replaced the one the view shows.
    // Every named owner must own a candidate in it.
    fn reviewed(self, config: &Config) -> Result<Reviewed> {
        let snapshot = state::snapshot(config, Access::Locked)
            .filter(|s| s.revision == self.revision)
            .context("Preview changed; scan and review again")?;
        let owners = self.owners.unwrap_or_default();
        let known = |owner: &&PathBuf| snapshot.candidates.iter().any(|c| &c.project == *owner);
        if let Some(unknown) = owners.iter().find(|owner| !known(owner)) {
            anyhow::bail!("Unknown owner {}", unknown.display());
        }
        Ok(Reviewed { snapshot, owners })
    }
}
// A manual cleanup accepted under the lock. No owners means all of them.
struct Reviewed {
    snapshot: Snapshot,
    owners: Vec<PathBuf>,
}
impl Service {
    pub fn new(config: Config) -> Result<Arc<Self>> {
        Self::with_clock(config, now)
    }
    pub(crate) fn with_clock(config: Config, clock: fn() -> u64) -> Result<Arc<Self>> {
        config.validate()?;
        let guard = state::try_lock(&config)?;
        let access = match guard {
            Some(_) => Access::Locked,
            None => Access::Shared,
        };
        let stored = Stored::read(&config, access);
        drop(guard);
        Ok(Arc::new(Self {
            config,
            view: Mutex::new(View {
                stored,
                busy: String::new(),
                error: String::new(),
            }),
            cancel: AtomicBool::new(false),
            clock,
        }))
    }
    // The view stays consistent field by field, so a panicked holder does not
    // take the daemon down with it.
    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn busy(&self) -> bool {
        !self.view().busy.is_empty()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn dispatch(self: &Arc<Self>, method: &str, params: Value) -> Result<Value> {
        let mut view = self.view();
        let idle = view.busy.is_empty();
        match method {
            "storage.getState" => {
                serde_json::from_value::<Empty>(params)?;
                self.state(&mut view)
            }
            "storage.cancel" => {
                serde_json::from_value::<Empty>(params)?;
                self.cancel();
                Ok(json!({"cancelling": !idle}))
            }
            "storage.setPolicy" => {
                ensure!(idle, "Storage operation is running");
                self.set_policy(&mut view, Policy::from_request(params)?)
            }
            "storage.scan" => {
                ensure!(idle, "Storage operation is running");
                serde_json::from_value::<Empty>(params)?;
                self.start(&mut view, None)
            }
            "storage.clean" => {
                ensure!(idle, "Storage operation is running");
                let selection: Selection = serde_json::from_value(params)?;
                selection.validate()?;
                self.start(&mut view, Some(selection))
            }
            _ => anyhow::bail!("Unsupported method: {method}"),
        }
    }
    fn state(&self, view: &mut View) -> Result<Value> {
        let mut busy = view.busy.clone();
        if busy.is_empty() {
            match state::try_lock(&self.config)? {
                Some(_lock) => view.stored = Stored::read(&self.config, Access::Locked),
                None => {
                    busy = match state::activity(&self.config) {
                        Some(Activity::Inventory) => "external inventory",
                        Some(Activity::Cleanup) => "external cleanup",
                        None => "external inventory or cleanup",
                    }
                    .into()
                }
            }
        }
        let stored = &view.stored;
        // Live, outside the snapshot: the panel caches the snapshot by revision.
        let live = scan::space(&self.config.home).ok();
        // What the armed shutdown cleanup would select right now. It differs
        // from the manual preview: ages are current and scan-time activity is
        // rechecked at shutdown instead.
        let shutdown_preview = (stored.snapshot.as_ref())
            .filter(|_| stored.policy.shutdown_enabled)
            .map(|snapshot| {
                let available = live.map_or(u64::MAX, |live| live.available);
                let planned = replan(
                    snapshot,
                    &stored.policy,
                    (self.clock)(),
                    Trigger::Shutdown,
                    available,
                );
                let eligible = planned.candidates.iter().filter(|c| c.eligible);
                json!({"bytes": eligible.clone().map(|c| c.bytes).sum::<u64>(),
                    "candidates": eligible.count()})
            });
        // Advice beside the snapshot, as its scan measured it: never read
        // from the disk here.
        let advisories = (stored.snapshot.as_ref()).map_or(vec![], |s| s.advisories.clone());
        let mut snapshot = serde_json::to_value(&stored.snapshot)?;
        if let Some(fields) = snapshot.as_object_mut() {
            fields.remove("advisories");
        }
        Ok(
            json!({"snapshot": snapshot, "policy": stored.policy, "live": live,
            "history": stored.history, "busy": busy, "error": view.error,
            "shutdown_preview": shutdown_preview, "interrupted": stored.interrupted,
            "advisories": advisories, "capabilities": CAPABILITIES}),
        )
    }
    fn set_policy(&self, view: &mut View, policy: Policy) -> Result<Value> {
        let _lock = state::lock(&self.config)?;
        if policy == state::policy(&self.config, Access::Locked) {
            return Ok(json!({"policy": policy}));
        }
        state::save_policy(&self.config, &policy)?;
        let stored = &mut view.stored;
        stored.policy = policy;
        // Keep measured identities for shutdown, but require the UI to
        // acknowledge a newly planned revision before manual cleanup.
        stored.snapshot = state::snapshot(&self.config, Access::Locked);
        if let Some(snapshot) = &mut stored.snapshot {
            snapshot.revision = revision();
            let available = scan::available(&self.config.home);
            plan(
                snapshot,
                &stored.policy,
                (self.clock)(),
                Trigger::Manual,
                available,
            );
            state::save_snapshot(&self.config, snapshot)?;
        }
        Ok(json!({"policy": stored.policy}))
    }
    // Accept a scan, or a cleanup of the reviewed snapshot followed by a scan.
    // The lock is held until the view shows the outcome. Revision and policy
    // come from the persisted state under that lock, never from the view.
    fn start(self: &Arc<Self>, view: &mut View, request: Option<Selection>) -> Result<Value> {
        let guard = state::try_lock(&self.config)?
            .context("Another storage inventory or cleanup is running")?;
        let cleanup = request.map(|r| r.reviewed(&self.config)).transpose()?;
        let policy = state::policy(&self.config, Access::Locked);
        self.cancel.store(false, Ordering::Relaxed);
        view.busy = if cleanup.is_some() { "cleanup" } else { "scan" }.into();
        view.error.clear();
        view.stored.policy = policy.clone();
        let service = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let (finished, result) = service.operate(cleanup.as_ref(), &policy);
            service.publish(finished, result);
        });
        Ok(json!({"accepted": true}))
    }
    fn operate(
        &self,
        cleanup: Option<&Reviewed>,
        policy: &Policy,
    ) -> (Option<Run>, Result<Snapshot>) {
        let config = &self.config;
        let finished = cleanup
            .map(|reviewed| {
                let owners = match reviewed.owners.as_slice() {
                    [] => Owners::All,
                    named => Owners::Only(named),
                };
                let cleanup = Cleanup {
                    owners,
                    ..Cleanup::live(config)
                };
                cleanup.run(
                    policy,
                    &reviewed.snapshot,
                    Trigger::Manual,
                    &self.cancel,
                    Trigger::Manual.seconds(),
                    (self.clock)(),
                )
            })
            .transpose();
        let finished = match finished {
            Ok(finished) => finished,
            Err(error) => return (None, Err(error)),
        };
        let previous = state::snapshot(config, Access::Locked);
        let result = scan::rescan(config, policy, &self.cancel, previous.as_ref());
        let result = result.and_then(|snapshot| {
            state::save_snapshot(config, &snapshot)?;
            Ok(snapshot)
        });
        (finished, result)
    }
    fn publish(&self, finished: Option<Run>, result: Result<Snapshot>) {
        let mut view = self.view();
        match result {
            Ok(snapshot) => view.stored.snapshot = Some(snapshot),
            Err(error) => view.error = format!("{error:#}"),
        }
        match state::read(&state::file(&self.config, state::HISTORY), Access::Locked) {
            Ok(Some(history)) => view.stored.history = history,
            Ok(None) => {}
            Err(error) => view.error = format!("History unavailable: {error:#}"),
        }
        // The cleanup itself succeeded; only its history row is missing (full
        // disk). Show it rather than lose it.
        if let Some(run) = finished
            && !view.stored.history.iter().any(|h| h.id == run.id)
        {
            view.stored.history.insert(0, run);
            if view.error.is_empty() {
                view.error = "Cleanup finished, but its history was not saved".into();
            }
        }
        view.busy.clear();
    }
}

fn failure(code: &str, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(API, ApiError::new(code, message))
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
        let policy = match method {
            "storage.getState" => {
                MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "storage")
            }
            "storage.scan" | "storage.clean" | "storage.setPolicy" | "storage.cancel" => {
                MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "storage")
            }
            _ => return failure("unsupported-method", method).to_string(),
        };
        let sender = header.sender().map(|s| s.as_str());
        let admitted = match self
            .boundary
            .call_policy(sender, method, params_json, policy)
        {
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
                    Err(error) => failure("storage-error", format!("{error:#}")),
                }
            })
            .await
    }
    // Inventory is polled only while the surface is open. No idle scan or
    // unbounded subscription lives beyond its UI owner.
    async fn subscribe(&self, _streams: Vec<String>) -> String {
        failure("unsupported-stream", "Use storage.getState").to_string()
    }
    async fn cancel(&self, _request_id: &str) -> String {
        failure(
            "request-not-found",
            "Use storage.cancel for the shared storage operation",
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
pub async fn serve(config: Config, shutdown: shelllist_daemon_tokio::Shutdown) -> Result<()> {
    let service = Service::new(config)?;
    let _connection = zbus::connection::Builder::session()
        .name(ENDPOINT.bus_name)
        .serve_at(
            ENDPOINT.object_path,
            Bus {
                // A request may name every agent session that is not in use
                // (thousands of paths), so requests get the framework's own
                // 1 MiB limit.
                boundary: shelllist_daemon_tokio::ServiceBoundary::with_limits(
                    API,
                    16,
                    4,
                    1024 * 1024,
                    16 * 1024 * 1024,
                ),
                service: service.clone(),
            },
        )
        .build()
        .await?;
    shutdown.wait().await;
    service.cancel();
    while service.busy() {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Service, Trigger, json, plan, scan, state};
    use crate::model::{Config, DAY, Policy, Run, now};
    use std::{fs, sync::atomic::AtomicBool};
    // A month from now, so that a fixture written just now is past retention
    // when cleanup measures its last use again (ctime cannot be backdated).
    fn next_month() -> u64 {
        now() + 31 * DAY
    }
    #[tokio::test]
    async fn an_accepted_cleanup_removes_the_reviewed_selection_and_records_it() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let config = Config {
            home: home.clone(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            agent_scratch: None,
            state_directory: None,
            policy: Policy::default(),
        };
        let profile = home.join("Projects/p/target/debug");
        fs::create_dir_all(profile.join("deps")).unwrap();
        fs::write(profile.join(".cargo-lock"), "").unwrap();
        fs::write(profile.join("deps/artifact"), "artifact").unwrap();
        // The preview the owner reviewed, planned at the service's time.
        let mut preview = scan::scan(&config, &config.policy, &AtomicBool::new(false)).unwrap();
        plan(
            &mut preview,
            &config.policy,
            next_month(),
            Trigger::Manual,
            u64::MAX,
        );
        assert!(preview.candidates[0].eligible);
        state::save(&state::file(&config, state::SNAPSHOT), &preview).unwrap();
        let service = Service::with_clock(config.clone(), next_month).unwrap();
        let accepted = service.dispatch("storage.clean", json!({"revision": preview.revision}));
        assert_eq!(accepted.unwrap(), json!({"accepted": true}));
        let mut state = service.dispatch("storage.getState", json!({})).unwrap();
        for _ in 0..1000 {
            if state["busy"] == "" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            state = service.dispatch("storage.getState", json!({})).unwrap();
        }
        assert_eq!((&state["busy"], &state["error"]), (&json!(""), &json!("")));
        let run: Run = serde_json::from_value(state["history"][0].clone()).unwrap();
        assert_eq!(
            (run.trigger.as_str(), run.removed),
            ("manual", 1),
            "{run:?}"
        );
        assert!(!profile.join("deps/artifact").exists());
        assert!(profile.join(".cargo-lock").exists());
        // The follow-up inventory replaced the reviewed preview.
        assert_ne!(state["snapshot"]["revision"], json!(preview.revision));
    }
    #[test]
    fn state_names_capabilities_and_what_another_lock_holder_is_doing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let config = Config {
            home: home.clone(),
            workspace_roots: vec![],
            observation_roots: vec![],
            agent_scratch: None,
            state_directory: None,
            policy: Policy::default(),
        };
        let service = Service::with_clock(config.clone(), now).unwrap();
        let busy = || service.dispatch("storage.getState", json!({})).unwrap()["busy"].clone();
        let state = service.dispatch("storage.getState", json!({})).unwrap();
        assert_eq!(state["busy"], "");
        for capability in [
            "owners",
            "agent-scratch",
            "auto",
            "units",
            "advisories",
            "observed",
        ] {
            assert!(
                state["capabilities"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(capability)),
                "{capability}"
            );
        }
        // Another process holds the lock without saying what it does.
        let held = state::lock(&config).unwrap();
        assert_eq!(busy(), "external inventory or cleanup");
        {
            let announced = state::announce(&config, state::Activity::Inventory);
            assert_eq!(busy(), "external inventory");
            state::declare(&config, state::Activity::Cleanup);
            assert_eq!(busy(), "external cleanup");
            drop(announced);
        }
        let activity = state::directory(&config).join("activity.json");
        assert!(!activity.exists());
        // Unreadable or unknown: the guess, and the file is left alone.
        fs::write(&activity, "\"defragmenting\"").unwrap();
        assert_eq!(busy(), "external inventory or cleanup");
        fs::write(&activity, "{").unwrap();
        assert_eq!(busy(), "external inventory or cleanup");
        assert!(activity.exists());
        // A stale file is never read once the lock is free.
        fs::write(&activity, "\"cleanup\"").unwrap();
        drop(held);
        assert_eq!(busy(), "");
    }
}
