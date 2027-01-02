//! Rust-only routing and durable launch receipts. Recovery never starts a process.
use crate::{
    model::{OperationResult, OperationStatus as Status},
    settings::ApplicationSettings,
};
use anyhow::{Context as _, Result, ensure};
use app_api::refusals::NotBegun;
use bar_api::{
    CompositorDaemon,
    compositor::workspaces::{
        Context, Create, CreateWorkspace, Lease, Lookup, ReadContext, ReadOperation, Recorded,
        ReleaseLease,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    AtomicFilePolicy, BlockingCaller,
    api::{CallTo, Daemon as _},
    read_bytes_bounded,
    workspace_wire::LaunchTarget,
};
use shelllist_daemon_tokio::frames::say;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// The compositor is asked several times for some of it.
const PATIENCE: Duration = Duration::from_secs(10);

/// The daemon that lends workspaces.
#[derive(Clone)]
pub(super) struct Lender {
    socket: Option<PathBuf>,
}

impl Lender {
    pub(super) fn in_directory(runtime_dir: Option<&Path>) -> Self {
        let name = format!("{}.sock", CompositorDaemon::SOCKET);
        Self {
            socket: runtime_dir.map(|it| it.join(name)),
        }
    }

    /// Without an answer nobody knows whether it was done, and it is not done again.
    pub(super) async fn call<C>(&self, params: C::Params) -> Result<C::Result>
    where
        C: CallTo<CompositorDaemon>,
        C::Params: Send + 'static,
        C::Result: Send + 'static,
        C::Refused: std::fmt::Debug + Send + Sync + 'static,
    {
        let socket = self.socket.clone().context("runtime directory required")?;
        let asked = tokio::task::spawn_blocking(move || {
            let mut daemon = BlockingCaller::connect(CompositorDaemon, &socket, PATIENCE)?;
            anyhow::Ok(daemon.call::<C>(&params, PATIENCE)?)
        });
        asked.await?
    }

    /// Where the user is now.
    pub(super) async fn context(&self) -> Result<Context> {
        let here = self.call::<ReadContext>(None).await.map_err(|error| {
            say(
                NotBegun::NoWorkspace,
                format!("the workspace owner does not answer: {error:#}"),
            )
        })?;
        Ok(here.context)
    }

    pub(super) async fn reserve(&self, request: Create) -> Result<Reservation> {
        let made = self.call::<CreateWorkspace>(request).await?;
        Ok(Reservation {
            lease: made.lease,
            lender: self.clone(),
        })
    }
}

pub(super) fn destination(
    target: LaunchTarget,
    settings: Option<&ApplicationSettings>,
    context: &Context,
    desktop_action: bool,
) -> Option<i64> {
    match target {
        LaunchTarget::Current => Some(context.workspace_id),
        LaunchTarget::New => None,
        LaunchTarget::Default => {
            if !desktop_action && settings.is_some_and(|s| s.new_workspace) {
                return None;
            }
            Some(
                settings
                    .and_then(ApplicationSettings::workspace)
                    .unwrap_or(context.workspace_id),
            )
        }
    }
}

pub(super) struct Reservation {
    pub(super) lease: Lease,
    lender: Lender,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let (lender, lease) = (self.lender.clone(), self.lease.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = lender.call::<ReleaseLease>(lease).await;
            });
        }
    }
}

/// Nothing is launched that is not written down first.
fn not_recorded(error: anyhow::Error) -> anyhow::Error {
    say(
        NotBegun::NotRecorded,
        format!("launch cannot be recorded: {error:#}"),
    )
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    /// The connection that asked for it, for as long as there is one. After that whoever
    /// knows its name may ask for it: a caller that has lost its connection has another one,
    /// and so has everybody after this daemon was started again.
    owner: Option<String>,
    request: Value,
    result: OperationResult,
    reservation: Option<Create>,
    receipt: Option<Value>,
    /// Dispatch evidence while a launch may still be starting; dropped once
    /// the launch settles, since recovery never reads it.
    #[serde(default)]
    baseline: Option<Value>,
    /// When the result became terminal; retained for idempotent lookups and
    /// lease recovery for as long as operation status itself.
    #[serde(default)]
    settled_at_ms: Option<u64>,
}

impl Record {
    fn settle(&mut self, now_ms: u64) {
        if self.result.status.is_over() {
            self.baseline = None;
            self.settled_at_ms.get_or_insert(now_ms);
        }
    }
}

/// Settled records stay as long as `RecentResults` keeps operation status:
/// idempotent request keys, owner lookups, and startup lease recovery (for a
/// release reply lost by a crash shortly after settling) all fit inside it.
const SETTLED_RETENTION_MS: u64 = super::operations::RETENTION.as_millis() as u64;
const MAX_RECORDS: usize = 4096;

#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32,
    session: String,
    records: BTreeMap<String, Record>,
}

impl Journal {
    fn read(path: &Path, session: &str) -> Result<Self> {
        let mut journal: Self = match read_bytes_bounded(path, 16 * 1024 * 1024)? {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Self {
                version: 1,
                session: session.into(),
                records: BTreeMap::new(),
            },
        };
        ensure!(
            journal.version == 1
                && journal.session == session
                && journal.records.len() <= MAX_RECORDS,
            "invalid launch journal"
        );
        let now = crate::history::now_milliseconds();
        for record in journal.records.values_mut() {
            record.owner = None;
            if !record.result.status.is_over() {
                record.result.status = Status::Unknown;
                record.result.message = "Daemon restarted; launch outcome may be indeterminate. Inspect windows; do not automatically relaunch.".into();
                record.result.revision += 1;
            }
            // Journals written before retention existed settle on this start.
            record.settle(now);
        }
        Ok(journal)
    }

    fn prune(&mut self, now_ms: u64) {
        self.records.retain(|_, record| {
            record
                .settled_at_ms
                .is_none_or(|at| now_ms.saturating_sub(at) < SETTLED_RETENTION_MS)
        });
    }
}

/// The in-memory journal is authoritative; the file is its durable copy.
/// After a failed write the file may lag behind (or, for an ambiguous atomic
/// replace, be either version), so `dirty` fences further admission: the next
/// admission first rewrites the whole journal and is refused while that still
/// fails. A failed admission is removed from memory again, so no lookup can
/// report an operation that never ran. Unlike a permanent poison flag, one
/// transient write failure (a full runtime directory, an interrupted rename)
/// no longer disables durable launches until the compositor session restarts.
pub(super) struct LaunchJournal {
    runtime_dir: Option<PathBuf>,
    loaded: Option<(PathBuf, Journal)>,
    dirty: bool,
}

impl LaunchJournal {
    pub(super) fn in_directory(runtime_dir: Option<PathBuf>) -> Self {
        Self {
            runtime_dir,
            loaded: None,
            dirty: false,
        }
    }

    fn load(&mut self) -> Result<&mut Journal> {
        let loaded = match self.loaded.take() {
            Some(loaded) => loaded,
            None => {
                let client = shelllist_hyprland::Client::default();
                let session = client
                    .instance_signature()?
                    .context("compositor session required")?
                    .to_owned();
                let root = self.runtime_dir.as_ref();
                let path = root
                    .context("runtime directory required")?
                    .join("app-daemon")
                    .join(format!("launches-{session}.json"));
                let journal = Journal::read(&path, &session)?;
                (path, journal)
            }
        };
        Ok(&mut self.loaded.insert(loaded).1)
    }

    async fn save(&mut self) -> Result<()> {
        // Until this write succeeds the file may not reflect memory.
        self.dirty = true;
        let (path, journal) = self.loaded.as_mut().context("launch journal not loaded")?;
        journal.prune(crate::history::now_milliseconds());
        let bytes = serde_json::to_vec(journal)?;
        ensure!(bytes.len() <= 16 * 1024 * 1024, "launch journal full");
        shelllist_daemon_tokio::write_bytes_atomic_async(
            path.clone(),
            bytes,
            AtomicFilePolicy::PRIVATE,
        )
        .await
        .context("launch journal write failed; it is retried before the next launch")?;
        self.dirty = false;
        Ok(())
    }

    fn mutate(&mut self, id: &str, change: impl FnOnce(&mut Record)) -> Result<()> {
        let record = self
            .load()?
            .records
            .get_mut(id)
            .context("launch not admitted")?;
        change(record);
        record.settle(crate::history::now_milliseconds());
        Ok(())
    }

    pub fn lookup(
        &mut self,
        id: &str,
        owner: Option<&str>,
        request: Option<&Value>,
    ) -> Result<Option<OperationResult>> {
        let Some(record) = self.load().map_err(not_recorded)?.records.get(id) else {
            return Ok(None);
        };
        ensure!(
            record.owner.is_none() || record.owner.as_deref() == owner,
            say(
                NotBegun::KeyOfAnother,
                "operation belongs to another caller"
            )
        );
        if let Some(request) = request {
            ensure!(
                &record.request == request,
                say(
                    NotBegun::KeyUsed,
                    "request key reused with different parameters"
                )
            );
        }
        Ok(Some(record.result.clone()))
    }

    /// Its connection has ended, so what it asked for belongs to nobody any more.
    pub fn release(&mut self, owner: &str) {
        let Some((_, journal)) = self.loaded.as_mut() else {
            return;
        };
        for record in journal.records.values_mut() {
            record.owner.take_if(|it| it == owner);
        }
    }

    pub async fn admit(
        &mut self,
        owner: Option<String>,
        request: Value,
        result: OperationResult,
    ) -> Result<()> {
        self.write_down(owner, request, result)
            .await
            .map_err(not_recorded)
    }

    async fn write_down(
        &mut self,
        owner: Option<String>,
        request: Value,
        result: OperationResult,
    ) -> Result<()> {
        self.load()?;
        if self.dirty {
            // Never admit a launch on top of state that is not yet durable.
            self.save().await?;
        }
        let journal = self.load()?;
        journal.prune(crate::history::now_milliseconds());
        ensure!(
            journal.records.len() < MAX_RECORDS,
            "launch journal admission limit reached"
        );
        let id = result.id.clone();
        ensure!(
            !journal.records.contains_key(&result.id),
            "duplicate launch operation"
        );
        journal.records.insert(
            result.id.clone(),
            Record {
                owner,
                request,
                result,
                reservation: None,
                receipt: None,
                baseline: None,
                settled_at_ms: None,
            },
        );
        let saved = self.save().await;
        if saved.is_err()
            && let Some((_, journal)) = self.loaded.as_mut()
        {
            // Refused: no later lookup may report it as accepted.
            journal.records.remove(&id);
        }
        saved
    }

    pub async fn reserve(&mut self, id: &str, request: Create) -> Result<()> {
        self.mutate(id, |record| record.reservation = Some(request))?;
        self.save().await
    }

    pub async fn receipt(
        &mut self,
        id: &str,
        receipt: &crate::launch::LaunchReceipt,
    ) -> Result<()> {
        let value = json!({"launch":receipt, "unit":receipt.unit, "roots":receipt.ownership_roots().collect::<Vec<_>>()});
        self.mutate(id, |record| record.receipt = Some(value))?;
        self.save().await
    }

    pub async fn handoff(&mut self, id: &str, baseline: Value) -> Result<()> {
        self.mutate(id, |record| record.baseline = Some(baseline))?;
        self.save().await
    }

    pub async fn update(&mut self, result: &OperationResult) -> Result<()> {
        // Non-launch operations retain their existing in-memory registry.
        let Some((_, journal)) = self.loaded.as_mut() else {
            return Ok(());
        };
        let Some(record) = journal.records.get_mut(&result.id) else {
            return Ok(());
        };
        record.result = result.clone();
        record.settle(crate::history::now_milliseconds());
        self.save().await
    }

    pub async fn recover(&mut self, lender: &Lender) -> Result<()> {
        let requests: Vec<_> = self
            .load()?
            .records
            .values()
            // A completed launch can also have lost its final release reply.
            // Fresh admissions may race startup recovery; leave those alone.
            .filter(|r| r.result.status.is_over())
            .filter_map(|r| r.reservation.clone())
            .collect();
        self.save().await?;
        for request in requests {
            let which = Lookup {
                session: request.context.session,
                request_id: request.request_id,
            };
            let recorded = lender.call::<ReadOperation>(which).await;
            if let Ok(Recorded::Reservation(reservation)) = recorded {
                let _ = lender.call::<ReleaseLease>(reservation.lease).await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal(path: PathBuf) -> LaunchJournal {
        let loaded = Journal::read(&path, "test-session").unwrap();
        LaunchJournal {
            runtime_dir: None,
            loaded: Some((path, loaded)),
            dirty: false,
        }
    }

    fn accepted() -> OperationResult {
        super::super::action::operation_result(
            "operation-key".into(),
            &super::super::ExecuteParams {
                launch_target: LaunchTarget::New,
                request_id: Some("key".into()),
                ..super::super::ExecuteParams::of("editor", super::super::ApplicationAction::Launch)
            },
            Status::Accepted,
            "accepted".into(),
            None,
        )
    }

    #[tokio::test]
    async fn durable_admission_recovers_unknown_without_replaying_or_writing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("launches.json");
        let request = json!({"launch_target":"new"});
        let mut owner = journal(path.clone());
        owner
            .admit(Some("caller".into()), request.clone(), accepted())
            .await
            .unwrap();
        assert!(
            owner
                .admit(Some("caller".into()), request.clone(), accepted())
                .await
                .is_err()
        );
        // While its connection is there, it is nobody else's.
        assert!(owner.lookup("operation-key", Some("other"), None).is_err());
        let original = std::fs::read(&path).unwrap();
        let mut restarted = journal(path.clone());
        // No connection outlives the daemon: now whoever knows the key may ask.
        assert_eq!(
            restarted
                .lookup("operation-key", Some("a new one"), Some(&request))
                .unwrap()
                .unwrap()
                .status,
            Status::Unknown
        );
        assert!(
            restarted
                .lookup("operation-key", Some("caller"), Some(&json!({})))
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(Journal::read(&path, "other-session").is_err());
        std::fs::write(&path, "broken").unwrap();
        assert!(Journal::read(&path, "test-session").is_err());
    }

    #[tokio::test]
    async fn failed_persistence_fences_admission_until_the_journal_is_written_again() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("launches.json");
        let mut owner = journal(path.clone());
        let mut other = accepted();
        other.id = "operation-other".into();
        owner.admit(None, json!({}), other).await.unwrap();
        std::fs::remove_file(&path).unwrap();
        // An unwritable journal refuses the launch, and forgets the refusal.
        std::fs::create_dir(&path).unwrap();
        assert!(owner.admit(None, json!({}), accepted()).await.is_err());
        assert!(owner.dirty);
        assert!(owner.lookup("operation-key", None, None).unwrap().is_none());
        // While the earlier state is still not durable, nothing is admitted.
        assert!(owner.admit(None, json!({}), accepted()).await.is_err());
        // Once writable again, the next admission first persists every earlier
        // change, then proceeds: no daemon or compositor restart is needed.
        std::fs::remove_dir(&path).unwrap();
        owner.admit(None, json!({}), accepted()).await.unwrap();
        assert!(!owner.dirty);
        let restarted = Journal::read(&path, "test-session").unwrap();
        assert!(restarted.records.contains_key("operation-other"));
        assert!(restarted.records.contains_key("operation-key"));
    }

    #[tokio::test]
    async fn settled_launches_drop_their_baseline_and_expire_with_operation_status() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("launches.json");
        let mut owner = journal(path.clone());
        let mut running = accepted();
        running.id = "operation-running".into();
        owner.admit(None, json!({}), running).await.unwrap();
        owner.admit(None, json!({}), accepted()).await.unwrap();
        owner
            .handoff("operation-key", json!({"windows": ["0x1"]}))
            .await
            .unwrap();
        let mut completed = accepted();
        completed.status = Status::Completed;
        owner.update(&completed).await.unwrap();
        let record = &Journal::read(&path, "test-session").unwrap().records["operation-key"];
        assert!(record.baseline.is_none());
        let settled = record.settled_at_ms.unwrap();
        // Status lookups and request keys stay valid for the retention window.
        let journal = &mut owner.loaded.as_mut().unwrap().1;
        journal.prune(settled + SETTLED_RETENTION_MS - 1);
        assert!(journal.records.contains_key("operation-key"));
        journal.prune(settled + SETTLED_RETENTION_MS);
        assert!(!journal.records.contains_key("operation-key"));
        // An unsettled launch is never pruned.
        assert!(journal.records.contains_key("operation-running"));
        journal.prune(u64::MAX);
        assert!(journal.records.contains_key("operation-running"));
        // Journals from before retention existed settle on load, not expire.
        let mut legacy = serde_json::to_value(&*journal).unwrap();
        legacy["records"]["operation-legacy"] = json!({"owner": null, "request": {}, "result": completed, "reservation": null, "receipt": null, "baseline": {"windows": []}});
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let loaded = Journal::read(&path, "test-session").unwrap();
        let record = &loaded.records["operation-legacy"];
        assert!(record.baseline.is_none() && record.settled_at_ms.is_some());
        assert_eq!(
            loaded.records["operation-running"].result.status,
            Status::Unknown
        );
    }
    #[test]
    fn routing_precedence_and_desktop_action_exception() {
        let context = Context {
            session: "s".into(),
            monitor: "m".into(),
            workspace_id: 17,
        };
        let settings = ApplicationSettings {
            category: Some(Some(crate::settings::Category::Code)),
            new_workspace: true,
        };
        assert_eq!(
            destination(LaunchTarget::Default, Some(&settings), &context, false),
            None
        );
        assert_eq!(
            destination(LaunchTarget::Default, Some(&settings), &context, true),
            Some(3)
        );
        assert_eq!(
            destination(LaunchTarget::Current, Some(&settings), &context, false),
            Some(17)
        );
        assert_eq!(destination(LaunchTarget::New, None, &context, false), None);
        assert_eq!(
            destination(LaunchTarget::Default, None, &context, false),
            Some(17)
        );
    }
}
