// The storage of one person: what is known about it, and the one thing at a time
// that is done with it. Callers ask for that, or the daemon begins it by itself.
use crate::{
    clean::{Cleanup, Owners},
    model::{
        Config, Interrupted, Inventory, Policy, Run, Snapshot, Trigger, now, plan, replan,
        revision, seconds,
    },
    scan,
    state::{self, Owner},
    tend::{self, waiting},
};
use anyhow::{Context as _, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, NotDone, Refused, Rule},
};
use shelllist_daemon_tokio::frames::refusal;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use storage_api::{
    model::{self, BegunBy, Doing, Selection, State, Work},
    params::{CleanParams, MOST_OWNERS},
    refusals::{Busy, NotCleaned},
};
use tokio::{sync::watch, task::AbortHandle};

// When the daemon looks for something to begin by itself: first a while after it
// started, for the session to come up, and then a while after it last had something
// to do.
#[derive(Clone, Copy)]
pub(crate) struct Pace {
    pub(crate) first: Duration,
    pub(crate) between: Duration,
}
impl Default for Pace {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(5 * 60),
            between: Duration::from_secs(5 * 60),
        }
    }
}
// How long a piece of work may take, whatever it says about itself: every scan and
// every cleanup has shorter limits of its own and looks at them between two steps.
// This is for a step that does not end, of a disk that does not answer.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    // The daemon's own inventory: 5 minutes for projects and caches, then 30 for what
    // is only observed.
    pub(crate) inventory: Duration,
    // Anything else. Cleaning under pressure is the longest: an inventory, 10 minutes
    // of removing with another inventory in between, and one afterwards.
    pub(crate) other: Duration,
    // How long it then has to come to its end.
    pub(crate) grace: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            inventory: Duration::from_secs(40 * 60),
            other: Duration::from_secs(25 * 60),
            grace: Duration::from_secs(30),
        }
    }
}
// How long a thorough inventory holds.
const INVENTORY: u64 = 12 * 3600;
// How long the daemon begins nothing by itself after a person has ended what it began,
// or after its time was over.
const QUIET: u64 = 3600;

// What is in the files, as it was read or written last.
struct View {
    snapshot: Option<Arc<Snapshot>>,
    policy: Policy,
    history: Vec<Run>,
    // Caches a stopped cleanup left partially deleted; the next cleanup that
    // reaches them finishes them first.
    interrupted: Vec<Interrupted>,
    running: Option<Running>,
    error: Option<String>,
    // The daemon is going away and begins nothing new.
    ending: bool,
    // That has stopped a cleanup. It was the last one of this daemon.
    cut_short: bool,
    // When a person, or the time that it has, last ended what the daemon had begun by
    // itself, in this session or in an earlier one.
    quiet_since: Option<u64>,
    // When a thorough inventory was last begun here, whatever became of it.
    inventory_at: Option<u64>,
}
struct Running {
    work: Work,
    // Whether it has come to removing anything.
    cleans: bool,
    cancel: Arc<AtomicBool>,
    // The time that it had, once that is over.
    overdue: Option<Duration>,
}
impl View {
    // Unreadable state is set aside and reads as defaults.
    fn read(config: &Config, at: u64) -> Self {
        let interrupted = state::interrupted(config).unwrap_or_default();
        // A checkpoint that cannot be recorded yet (full disk) stays for the
        // next attempt; it must not keep the daemon from starting.
        if let Err(error) = state::recover(config) {
            tracing::error!("interrupted cleanup not recovered: {error:#}");
        }
        let policy = state::policy(config);
        Self {
            snapshot: preview(config, &policy, at),
            policy,
            history: state::history(config),
            interrupted,
            running: None,
            error: None,
            ending: false,
            cut_short: false,
            quiet_since: state::quiet_since(config),
            inventory_at: None,
        }
    }
    // Whether something may be begun.
    fn free<E>(&self, running: E) -> Result<(), Refused<E>> {
        if self.ending {
            return Err(Refused::NotDone(NotDone::Stopping));
        }
        match self.running {
            Some(_) => Err(Refused::Said(running)),
            None => Ok(()),
        }
    }
    // Whether the daemon measures thoroughly again at `at`. The time is that of the
    // inventory and not of the daemon, so a new session does not measure at once.
    fn inventory_due(&self, at: u64) -> bool {
        let observed = self.snapshot.as_ref().and_then(|it| it.observed.as_ref());
        let measured = observed.filter(|it| it.thorough).map(|it| it.measured_at);
        let holds = |begun: u64| waiting(at, begun.saturating_add(INVENTORY), INVENTORY);
        !(measured.is_some_and(holds) || self.inventory_at.is_some_and(holds))
    }
}

// The saved inventory with a plan of `policy`. What was planned under another one gets
// a new plan, and a new revision, so that it is looked at before a cleanup takes it. A
// cleanup takes only what is in the file: without room for it there, it is shown and
// refused.
fn preview(config: &Config, policy: &Policy, at: u64) -> Option<Arc<Snapshot>> {
    let mut snapshot = state::snapshot(config)?;
    if snapshot.policy != *policy {
        snapshot.revision = revision();
        let available = scan::available(&config.home);
        plan(&mut snapshot, policy, at, Trigger::Manual, available);
        if let Err(error) = state::save_snapshot(config, &snapshot) {
            tracing::warn!("inventory not saved with its new plan: {error:#}");
        }
    }
    Some(Arc::new(snapshot))
}

pub(crate) struct Storage {
    // Nobody else reads or writes the state, or deletes anything, while this lives.
    holder: Owner,
    view: Mutex<View>,
    busy: watch::Sender<bool>,
    // Something has not ended although its time was over.
    stuck: watch::Sender<bool>,
    limits: Limits,
    // The time ages and last use are judged against: now, except in tests.
    clock: fn() -> u64,
}
// What a piece of work leaves for the view.
struct Done {
    run: Option<Run>,
    // A measured inventory that is saved, with the membership that the file has not.
    snapshot: Option<Snapshot>,
    error: Option<anyhow::Error>,
}
impl Done {
    fn measured(run: Option<Run>, result: Result<Option<Snapshot>>) -> Self {
        let (snapshot, error) = match result {
            Ok(snapshot) => (snapshot, None),
            Err(error) => (None, Some(error)),
        };
        Self {
            run,
            snapshot,
            error,
        }
    }
}
// Work is over however it ends, also with a panic.
struct UntilDone<'a>(&'a Storage, AbortHandle);
impl Drop for UntilDone<'_> {
    fn drop(&mut self) {
        self.1.abort();
        let mut view = self.0.view();
        if std::thread::panicking() {
            view.error = Some("The work broke off; the journal says where".into());
        }
        view.running = None;
        // Before another thread can have the view, and begin something else with it.
        self.0.busy.send_replace(false);
    }
}

impl Storage {
    // Takes the state for as long as this lives.
    pub(crate) fn new(config: Config) -> Result<Arc<Self>> {
        Self::with(config, now, Limits::default())
    }
    #[cfg(test)]
    pub(crate) fn with_clock(config: Config, clock: fn() -> u64) -> Result<Arc<Self>> {
        Self::with(config, clock, Limits::default())
    }
    fn with(config: Config, clock: fn() -> u64, limits: Limits) -> Result<Arc<Self>> {
        config.validate()?;
        let holder = state::own(config)?;
        Ok(Arc::new(Self {
            view: Mutex::new(View::read(holder.config(), clock())),
            holder,
            busy: watch::Sender::new(false),
            stuck: watch::Sender::new(false),
            limits,
            clock,
        }))
    }
    fn config(&self) -> &Config {
        self.holder.config()
    }
    // The view stays consistent field by field, so a panicked holder does not
    // take the daemon down with it.
    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // What callers ask. All of these read or write files: not for an async thread.

    pub(crate) fn state(&self) -> State {
        let live = scan::space(&self.config().home).ok();
        let view = self.view();
        let snapshot = view.snapshot.clone();
        let interrupted = view.interrupted.iter().map(|it| model::Interrupted {
            path: it.path.clone(),
            project: it.project.clone(),
            kind: it.kind,
        });
        let state = State {
            work: view.running.as_ref().map(|it| it.work),
            error: view.error.clone(),
            policy: view.policy.clone(),
            live,
            inventory: snapshot.as_ref().map(|it| it.revision.clone()),
            last_run: view.history.first().map(|run| run.id.clone()),
            at_shutdown: None,
            interrupted: interrupted.collect(),
            // As the scan measured it: never read from the disk here.
            advisories: (snapshot.as_ref()).map_or_else(Vec::new, |it| it.advisories.clone()),
        };
        drop(view);
        // It differs from what the inventory shows as eligible: ages are current and
        // scan-time activity is rechecked at the end instead.
        let at_shutdown = snapshot
            .filter(|_| Trigger::Shutdown.permitted(&state.policy))
            .map(|snapshot| {
                let available = live.map_or(u64::MAX, |live| live.available);
                let (at, trigger) = ((self.clock)(), Trigger::Shutdown);
                let planned = replan(&snapshot, &state.policy, at, trigger, available);
                let eligible = planned.candidates.iter().filter(|c| c.eligible);
                Selection {
                    bytes: eligible.clone().map(|c| c.bytes).sum(),
                    candidates: eligible.count(),
                }
            });
        State {
            at_shutdown,
            ..state
        }
    }
    pub(crate) fn inventory(&self) -> Option<Inventory> {
        let snapshot = self.view().snapshot.clone();
        snapshot.map(|it| it.inventory())
    }
    pub(crate) fn history(&self) -> Vec<Run> {
        self.view().history.clone()
    }
    pub(crate) fn scan(self: &Arc<Self>) -> Answer<(), Busy> {
        let mut view = self.view();
        view.free(Busy::Running)?;
        view.policy = state::policy(self.config());
        let policy = view.policy.clone();
        let work = Work {
            doing: Doing::Inventory,
            begun_by: BegunBy::Person,
        };
        self.begin(&mut view, work, move |storage, cancel| {
            Done::measured(None, storage.measure(&policy, cancel).map(Some))
        });
        Ok(())
    }
    pub(crate) fn clean(self: &Arc<Self>, asked: CleanParams) -> Answer<(), NotCleaned> {
        let owners = valid_owners(asked.owners)?;
        let mut view = self.view();
        view.free(NotCleaned::Running)?;
        // What is in the files, and not what was there when the daemon read them last:
        // the plan that was looked at, of the policy that holds.
        view.policy = state::policy(self.config());
        let policy = view.policy.clone();
        let shown = |it: &Snapshot| it.revision == asked.revision && it.policy == policy;
        let Some(reviewed) = state::snapshot(self.config()).filter(shown) else {
            view.snapshot = preview(self.config(), &policy, (self.clock)());
            return Err(Refused::Said(NotCleaned::PreviewChanged));
        };
        let known = |owner: &PathBuf| reviewed.candidates.iter().any(|c| c.project == *owner);
        if let Some(owner) = owners.iter().flatten().find(|owner| !known(owner)) {
            let owner = owner.clone();
            return Err(Refused::Said(NotCleaned::UnknownOwner { owner }));
        }
        let work = Work {
            doing: Doing::Cleanup,
            begun_by: BegunBy::Person,
        };
        self.begin(&mut view, work, move |storage, cancel| {
            storage.clean_reviewed(&policy, &reviewed, owners.as_deref(), cancel)
        });
        Ok(())
    }
    pub(crate) fn cancel(&self) -> bool {
        let mut view = self.view();
        let Some(running) = &view.running else {
            return false;
        };
        running.cancel.store(true, Ordering::Relaxed);
        if running.work.begun_by == BegunBy::Schedule {
            self.be_quiet(&mut view);
        }
        true
    }
    // Begins nothing by itself for a while, and neither does the next daemon.
    fn be_quiet(&self, view: &mut View) {
        let at = (self.clock)();
        view.quiet_since = Some(at);
        if let Err(error) = state::save_quiet_since(self.config(), at) {
            tracing::error!("only this session knows that it was told to be quiet: {error:#}");
        }
    }
    pub(crate) fn set_policy(&self, policy: Policy) -> Answer<Policy, Busy> {
        policy.check()?;
        let mut view = self.view();
        view.free(Busy::Running)?;
        if policy == state::policy(self.config()) {
            view.policy = policy.clone();
            return Ok(policy);
        }
        // Nothing has changed until this is saved.
        state::save_policy(self.config(), &policy)
            .context("save the policy")
            .map_err(refusal)?;
        view.policy = policy.clone();
        // Keep measured identities for the end of the session, but let whoever shows
        // the inventory acknowledge a newly planned revision before a cleanup.
        view.snapshot = preview(self.config(), &policy, (self.clock)());
        Ok(policy)
    }

    // What is done. One at a time: `free` was asked while `view` was held.

    fn begin(
        self: &Arc<Self>,
        view: &mut View,
        work: Work,
        task: impl FnOnce(&Self, &AtomicBool) -> Done + Send + 'static,
    ) {
        self.begin_within(self.limits.other, view, work, task);
    }
    fn begin_within(
        self: &Arc<Self>,
        limit: Duration,
        view: &mut View,
        work: Work,
        task: impl FnOnce(&Self, &AtomicBool) -> Done + Send + 'static,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        view.running = Some(Running {
            work,
            cleans: work.doing == Doing::Cleanup,
            cancel: Arc::clone(&cancel),
            overdue: None,
        });
        view.error = None;
        self.busy.send_replace(true);
        let (storage, grace) = (Arc::downgrade(self), self.limits.grace);
        let watch = tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            if let Some(storage) = storage.upgrade() {
                storage.end_overdue(limit);
            }
            tokio::time::sleep(grace).await;
            if let Some(storage) = storage.upgrade() {
                storage.stuck.send_replace(true);
            }
        });
        let watch = watch.abort_handle();
        let storage = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let over = UntilDone(&storage, watch);
            let done = task(&storage, &cancel);
            storage.publish(done, cancel.load(Ordering::Relaxed));
            drop(over);
        });
    }
    // What goes on has had its time.
    fn end_overdue(&self, limit: Duration) {
        let mut view = self.view();
        let Some(running) = &mut view.running else {
            return;
        };
        running.overdue = Some(limit);
        running.cancel.store(true, Ordering::Relaxed);
        tracing::error!("{:?} ended after {limit:?}, its limit", running.work);
        if running.work.begun_by == BegunBy::Schedule {
            self.be_quiet(&mut view);
        }
    }
    // Ready when work goes on although its time is over, and its grace too.
    pub(crate) async fn stuck(&self) {
        let _ = self.stuck.subscribe().wait_for(|stuck| *stuck).await;
    }
    fn progress(&self, doing: Doing) {
        let mut view = self.view();
        if let Some(running) = &mut view.running {
            running.work.doing = doing;
            running.cleans |= doing == Doing::Cleanup;
        }
    }
    // An inventory someone waits for.
    fn measure(&self, policy: &Policy, cancel: &AtomicBool) -> Result<Snapshot> {
        let config = self.config();
        let previous = state::snapshot(config);
        let snapshot = scan::rescan(config, policy, cancel, previous.as_ref())?;
        state::save_snapshot(config, &snapshot)?;
        Ok(snapshot)
    }
    // What a person has looked at, and then an inventory of what is left.
    fn clean_reviewed(
        &self,
        policy: &Policy,
        reviewed: &Snapshot,
        owners: Option<&[PathBuf]>,
        cancel: &AtomicBool,
    ) -> Done {
        let trigger = Trigger::Manual;
        let cleanup = Cleanup {
            owners: owners.map_or(Owners::All, Owners::Only),
            ..Cleanup::live(&self.holder)
        };
        let (limit, at) = (seconds(trigger), (self.clock)());
        match cleanup.run(policy, reviewed, trigger, cancel, limit, at) {
            Ok(run) => {
                self.progress(Doing::Inventory);
                Done::measured(Some(run), self.measure(policy, cancel).map(Some))
            }
            Err(error) => Done::measured(None, Err(error)),
        }
    }
    // The inventory that the daemon makes by itself. One that was stopped is not
    // saved: what there is already is about more of the disk.
    fn measure_thoroughly(&self, policy: &Policy, cancel: &AtomicBool) -> Result<Option<Snapshot>> {
        let snapshot = scan::inventory(self.config(), policy, cancel, (self.clock)())?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        state::save_snapshot(self.config(), &snapshot)?;
        Ok(Some(snapshot))
    }
    fn publish(&self, done: Done, cancelled: bool) {
        // Files that hold a few megabytes are read without the lock: nobody else
        // writes them before the work is over.
        let mut now = View::read(self.config(), (self.clock)());
        let mut error = match done.error {
            // Who ended it knows why it did not come to its end.
            Some(_) if cancelled => None,
            Some(error) => {
                tracing::error!("storage work failed: {error:#}");
                Some(format!("{error:#}"))
            }
            None => None,
        };
        // The cleanup itself succeeded; only its history row is missing (full
        // disk). Show it rather than lose it.
        if let Some(run) = done.run
            && !now.history.iter().any(|h| h.id == run.id)
        {
            now.history.insert(0, run);
            now.history.truncate(state::RUNS);
            error.get_or_insert("Cleanup finished, but its history was not saved".into());
        }
        let mut view = self.view();
        if let Some(limit) = view.running.as_ref().and_then(|it| it.overdue) {
            let minutes = limit.as_secs() / 60;
            error = Some(format!(
                "Ended after {minutes} minutes, the most it may take"
            ));
        }
        view.snapshot = done.snapshot.map(Arc::new).or(now.snapshot);
        view.policy = now.policy;
        view.history = now.history;
        view.interrupted = now.interrupted;
        view.error = error;
    }

    // What the daemon does by itself, for as long as somebody waits for this.

    pub(crate) async fn keep(self: &Arc<Self>, pace: Pace) {
        tokio::time::sleep(pace.first).await;
        // Cleaning waits for one more look.
        let mut settled = false;
        loop {
            let storage = Arc::clone(self);
            let look = tokio::task::spawn_blocking(move || storage.look(settled)).await;
            if let Err(error) = look {
                tracing::error!("nothing begun: {error}");
            }
            // Also what a person has begun meanwhile.
            self.idle().await;
            settled = true;
            tokio::time::sleep(pace.between).await;
        }
    }
    // Begins what is due, if anything is. Almost every look reads the policy and the
    // free space, and that is all.
    pub(crate) fn look(self: &Arc<Self>, settled: bool) {
        let at = (self.clock)();
        let mut view = self.view();
        let quiet = |since: u64| waiting(at, since.saturating_add(QUIET), QUIET);
        if view.free(()).is_err() || view.quiet_since.is_some_and(quiet) {
            return;
        }
        // It may have been found unreadable, and everything off then.
        view.policy = state::policy(self.config());
        let policy = view.policy.clone();
        let work = Work {
            doing: Doing::Inventory,
            begun_by: BegunBy::Schedule,
        };
        let limits = self.limits;
        if view.inventory_due(at) {
            view.inventory_at = Some(at);
            self.begin_within(limits.inventory, &mut view, work, move |storage, cancel| {
                Done::measured(None, storage.measure_thoroughly(&policy, cancel))
            });
        } else if settled && tend::due(&self.holder, at) {
            self.begin(&mut view, work, move |storage, cancel| {
                let progress = |doing| storage.progress(doing);
                match tend::tend(&storage.holder, at, cancel, &progress) {
                    Ok(run) => Done::measured(run, Ok(None)),
                    Err(error) => Done::measured(None, Err(error)),
                }
            });
        }
    }

    // The end.

    // Ends what is under way at its next step, and begins nothing any more.
    pub(crate) fn end(&self) {
        let mut view = self.view();
        view.ending = true;
        let Some(running) = &view.running else {
            return;
        };
        running.cancel.store(true, Ordering::Relaxed);
        view.cut_short |= running.cleans;
    }
    pub(crate) async fn idle(&self) {
        // It fails when the sender is gone, which is `self`.
        let _ = self.busy.subscribe().wait_for(|busy| !busy).await;
    }
    // The last thing of a session, if the owner wants it. Not after a cleanup that the
    // end has just stopped: another one would go on with what was to end.
    pub(crate) fn clean_at_the_end(&self) {
        if self.view().cut_short {
            tracing::info!("not cleaned at the end of the session: a cleanup was under way");
            return;
        }
        let limit = seconds(Trigger::Shutdown);
        match crate::clean::shutdown(&self.holder, limit, (self.clock)()) {
            Ok(Some(run)) => tracing::info!(
                reclaimed = run.reclaimed,
                removed = run.removed,
                skipped = run.skipped,
                "cleaned at the end of the session"
            ),
            Ok(None) => {}
            Err(error) => tracing::error!("not cleaned at the end of the session: {error:#}"),
        }
    }
}

// Whom a request names, when what it names keeps the rules.
fn valid_owners(owners: Option<Vec<PathBuf>>) -> Answer<Option<Vec<PathBuf>>, NotCleaned> {
    let rule = match owners.as_deref() {
        Some([]) => Rule::Empty,
        Some(named) if named.len() > MOST_OWNERS => Rule::Length {
            least: 1,
            most: MOST_OWNERS as u32,
        },
        _ => return Ok(owners),
    };
    let field = field_name!("owners");
    Err(Refused::Invalid { field, rule })
}

#[cfg(test)]
mod tests;
