// The storage of one person: what is known about it, and the one thing at a time
// that is done with it. Callers ask for that, or the daemon begins it by itself.
use crate::{
    clean::{self, Cleanup, Owners},
    course::{Course, Deadline},
    model::{
        Config, Inventory, Policy, Run, Snapshot, Trigger, now, plan, replan, resolved, revision,
        seconds,
    },
    scan,
    state::{self, Owner, Standing},
    tend::{self, waiting},
};
use anyhow::{Context as _, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, NotDone, Refused, Rule},
};
use shelllist_daemon_tokio::frames::refusal;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use storage_api::{
    model::{BegunBy, Doing, Leftover, Selection, State, WaitsFor, Work},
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
    // How long it then has to come to its end, before the process ends.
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
// What the process ends with when something in it does not.
const DOES_NOT_END: i32 = 70;
// How long a thorough inventory holds.
const INVENTORY: u64 = 12 * 3600;
// How long the daemon begins nothing by itself after a person has ended what it began,
// or after its time was over.
const QUIET: u64 = 3600;

// What is in the files, as it was read or written last.
struct View {
    snapshot: Option<Arc<Snapshot>>,
    standing: Standing,
    history: Vec<Run>,
    // What cleanups have taken out of caches and not deleted to the end.
    leftovers: Vec<Leftover>,
    // Why no room is kept for cleaning a full disk.
    no_reserve: Option<String>,
    // How often that was made anew and looked at, by work and by a policy.
    reserves: u64,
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
    course: Arc<Course>,
}
impl View {
    // Unreadable state is set aside and reads as defaults.
    fn read(holder: &Owner, at: u64, can_clean: bool) -> Self {
        // A checkpoint that cannot be recorded yet (full disk) stays for the
        // next attempt; it must not keep the daemon from starting.
        if let Err(error) = state::recover(holder) {
            tracing::error!("interrupted cleanup not recovered: {error:#}");
        }
        let standing = state::policy(holder);
        Self {
            snapshot: preview(holder, &standing, at),
            history: state::history(holder),
            leftovers: left(holder, &standing, can_clean),
            no_reserve: no_reserve(holder, can_clean),
            reserves: 0,
            standing,
            running: None,
            error: None,
            ending: false,
            cut_short: false,
            quiet_since: None,
            inventory_at: None,
        }
    }
    // What is left now. What waits for somebody to make room in its place is told once, and
    // not at every turn: it is a state, and not an error.
    fn now_left(&mut self, left: Vec<Leftover>, no_reserve: Option<String>) {
        let waits = |it: &&Leftover| it.waits_for == WaitsFor::Place;
        for new in left.iter().filter(waits) {
            if !self
                .leftovers
                .iter()
                .filter(waits)
                .any(|it| it.at == new.at)
            {
                let (at, path) = (new.at.display(), new.path.as_deref());
                let path = path.map_or("a place that is not known".into(), Path::to_string_lossy);
                tracing::warn!("{at} was not deleted, and waits until it can go back to {path}");
            }
        }
        self.leftovers = left;
        if let Some(why) = &no_reserve
            && self.no_reserve != no_reserve
        {
            tracing::warn!("{why}");
        }
        self.no_reserve = no_reserve;
        self.reserves += 1;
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

// What cleanups have taken out and not deleted. Where nothing can be removed it is only looked
// at, and nothing of it is put back.
fn left(holder: &Owner, standing: &Standing, can_clean: bool) -> Vec<Leftover> {
    match can_clean {
        true => clean::settle(holder, &standing.policy),
        false => clean::only_look(holder, &standing.policy),
    }
}
// Why no room is kept for cleaning a full disk. Where nothing can be removed it is of no use.
fn no_reserve(holder: &Owner, can_clean: bool) -> Option<String> {
    clean::no_reserve(holder).filter(|_| can_clean)
}
// How many of them a caller gets.
const MOST_LEFTOVERS: usize = 64;

// A cleanup that came to its end, or one that a person, its time or an error has ended.
const fn ended(run: &Run) -> &'static str {
    match run.cancelled || run.timed_out || run.error.is_some() {
        true => "has ended",
        false => "went through",
    }
}
// What went wrong after a cleanup that has done what it could: what is known of it or of the
// disk now could not be saved, or there was no new inventory. On a full disk that is so as a
// rule, and it says nothing about the cleanup.
fn after(run: &Run, saved: bool, error: &anyhow::Error) -> String {
    let ended = ended(run);
    let missing = match (state::no_room(error), saved) {
        (true, true) => "only the inventory after it could not be saved",
        (true, false) => "only its record and the inventory after it could not be saved",
        (false, true) => "there is no new inventory after it",
        (false, false) => "its record was not saved, and there is no new inventory after it",
    };
    format!("The cleanup {ended}, but {missing}: {error:#}")
}

// The saved inventory with a plan of the policy that holds. What was planned under another
// one, or under the same one before it was another one for a while, gets
// a new plan, and a new revision, so that it is looked at before a cleanup takes it. A
// cleanup takes only what is in the file: without room for it there, it is shown and
// refused.
fn preview(holder: &Owner, standing: &Standing, at: u64) -> Option<Arc<Snapshot>> {
    let mut snapshot = state::snapshot(holder)?;
    if !planned_under(&snapshot, standing) {
        snapshot.revision = revision();
        let available = scan::available(&holder.config().home);
        plan(
            &mut snapshot,
            &standing.policy,
            at,
            Trigger::Manual,
            available,
        );
        if let Err(error) = state::save_snapshot(holder, &mut snapshot, standing.generation) {
            tracing::warn!("inventory not saved with its new plan: {error:#}");
        }
    }
    Some(Arc::new(snapshot))
}

fn planned_under(snapshot: &Snapshot, standing: &Standing) -> bool {
    snapshot.policy_generation == standing.generation && snapshot.policy == standing.policy
}

pub(crate) struct Storage {
    // Nobody else reads or writes the state, or deletes anything, while this lives.
    holder: Owner,
    // Why nothing can be removed here, if that is so. It is looked at once, at the start.
    cannot_clean: Option<String>,
    view: Mutex<View>,
    busy: watch::Sender<bool>,
    deadline: Deadline,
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
        self.0.deadline.lift();
        let mut view = self.0.view();
        if std::thread::panicking() {
            view.error = Some("The work broke off; the journal says where".into());
            // It may have given the reserve up, or made it anew.
            view.reserves += 1;
        }
        view.running = None;
        // Before another thread can have the view, and begin something else with it.
        self.0.busy.send_replace(false);
    }
}

impl Storage {
    // Takes the state for as long as this lives.
    pub(crate) fn new(config: Config) -> Result<Arc<Self>> {
        let expire = || std::process::exit(DOES_NOT_END);
        Self::with(config, now, Limits::default(), expire)
    }
    #[cfg(test)]
    pub(crate) fn with_clock(config: Config, clock: fn() -> u64) -> Result<Arc<Self>> {
        Self::with(config, clock, Limits::default(), || ())
    }
    fn with(
        config: Config,
        clock: fn() -> u64,
        limits: Limits,
        expire: impl FnOnce() + Send + 'static,
    ) -> Result<Arc<Self>> {
        config.validate()?;
        let holder = state::own(config)?;
        let at = clock();
        let unable = clean::able(&holder).err();
        let cannot_clean = unable.map(|error| format!("{error:#}"));
        if let Some(why) = &cannot_clean {
            tracing::error!("nothing is removed, by nobody: {why}");
        }
        let mut view = View {
            quiet_since: state::quiet_since(&holder, at),
            ..View::read(&holder, at, cannot_clean.is_none())
        };
        let left = std::mem::take(&mut view.leftovers);
        let no_reserve = view.no_reserve.take();
        view.now_left(left, no_reserve);
        Ok(Arc::new(Self {
            view: Mutex::new(view),
            holder,
            cannot_clean,
            busy: watch::Sender::new(false),
            deadline: Deadline::new(expire)?,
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
        let can_clean = self.cannot_clean.is_none();
        self.state_with(|| no_reserve(&self.holder, can_clean))
    }
    // With a look at the reserve, which takes a moment in which anything can happen.
    fn state_with(&self, no_reserve: impl FnOnce() -> Option<String>) -> State {
        let live = scan::space(&self.config().home).ok();
        // Somebody can put something into the place of the reserve at any time. Work gives it up
        // and makes it again, and so does a policy: who looks then sees it half made, and what
        // holds is what was seen before or after that. It is looked at without the view: whoever
        // wants that does not wait for a disk.
        let quiet = |view: &View| view.running.is_none().then_some(view.reserves);
        let before = quiet(&self.view());
        let no_reserve = before.map(|_| no_reserve());
        let view = self.view();
        let no_reserve = no_reserve.filter(|_| quiet(&view) == before);
        let snapshot = view.snapshot.clone();
        let state = State {
            work: view.running.as_ref().map(|it| it.work),
            error: view.error.clone(),
            policy: view.standing.policy.clone(),
            switched_off: view.standing.switched_off.clone(),
            live,
            inventory: snapshot.as_ref().map(|it| it.revision.clone()),
            last_run: view.history.first().map(|run| run.id.clone()),
            at_shutdown: None,
            cannot_clean: self.cannot_clean.clone(),
            leftovers: (view.leftovers.iter().take(MOST_LEFTOVERS).cloned()).collect(),
            leftovers_left_out: view.leftovers.len().saturating_sub(MOST_LEFTOVERS),
            no_reserve: no_reserve.unwrap_or_else(|| view.no_reserve.clone()),
            // As the scan measured it: never read from the disk here.
            advisories: (snapshot.as_ref()).map_or_else(Vec::new, |it| it.advisories.clone()),
        };
        drop(view);
        // It differs from what the inventory shows as eligible: ages are current and
        // scan-time activity is rechecked at the end instead.
        let at_shutdown = snapshot
            .filter(|_| Trigger::Shutdown.permitted(&state.policy) && self.cannot_clean.is_none())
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
        view.standing = state::policy(&self.holder);
        let standing = view.standing.clone();
        let work = Work {
            doing: Doing::Inventory,
            begun_by: BegunBy::Person,
        };
        self.begin(&mut view, work, move |storage, course| {
            Done::measured(None, storage.measure(&standing, course).map(Some))
        });
        Ok(())
    }
    pub(crate) fn clean(self: &Arc<Self>, asked: CleanParams) -> Answer<(), NotCleaned> {
        let owners = valid_owners(asked.owners)?;
        let mut view = self.view();
        view.free(NotCleaned::Running)?;
        if self.cannot_clean.is_some() {
            return Err(Refused::Said(NotCleaned::CannotClean));
        }
        // What is in the files, and not what was there when the daemon read them last:
        // the plan that was looked at, of the policy that holds.
        view.standing = state::policy(&self.holder);
        let standing = view.standing.clone();
        let shown = |it: &Snapshot| it.revision == asked.revision && planned_under(it, &standing);
        let Some(reviewed) = state::snapshot(&self.holder).filter(shown) else {
            view.snapshot = preview(&self.holder, &standing, (self.clock)());
            return Err(Refused::Said(NotCleaned::PreviewChanged));
        };
        // What is left of an agent session is in no inventory, and only its name reaches it.
        let known = |owner: &PathBuf| {
            reviewed.candidates.iter().any(|c| c.project == *owner)
                || (view.leftovers.iter()).any(|it| it.owner.as_ref() == Some(owner))
        };
        if let Some(owner) = owners.iter().flatten().find(|owner| !known(owner)) {
            let owner = owner.clone();
            return Err(Refused::Said(NotCleaned::UnknownOwner { owner }));
        }
        let work = Work {
            doing: Doing::Cleanup,
            begun_by: BegunBy::Person,
        };
        self.begin(&mut view, work, move |storage, course| {
            storage.clean_reviewed(&standing, &reviewed, owners.as_deref(), course)
        });
        Ok(())
    }
    // Nothing is written here: what the daemon has begun has its mark already, and when
    // that is over it writes down since when it is to be quiet.
    pub(crate) fn cancel(&self) -> bool {
        let mut view = self.view();
        let Some(running) = &view.running else {
            return false;
        };
        if !running.course.cancel() {
            return false;
        }
        if running.work.begun_by == BegunBy::Schedule {
            // It cannot be over before it has this view, to publish what it has done.
            running.course.be_quiet_after();
            view.quiet_since = Some((self.clock)());
        }
        true
    }
    pub(crate) fn set_policy(&self, policy: Policy) -> Answer<Policy, Busy> {
        policy.check()?;
        let policy = where_it_leads(policy)?;
        let mut view = self.view();
        view.free(Busy::Running)?;
        let standing = state::policy(&self.holder);
        // What is in doubt is saved again, also when it is the same.
        if policy == standing.policy && standing.switched_off.is_none() {
            view.standing = standing;
            return Ok(policy);
        }
        let saved = state::save_policy(&self.holder, &policy).context("save the policy");
        // Also when it was not saved: everything may be off by now.
        view.standing = state::policy(&self.holder);
        // Keep measured identities for the end of the session, but let whoever shows
        // the inventory acknowledge a newly planned revision before a cleanup.
        view.snapshot = preview(&self.holder, &view.standing, (self.clock)());
        // What is left waits for something else when its place is pinned now, or no longer.
        let can_clean = self.cannot_clean.is_none();
        let left = left(&self.holder, &view.standing, can_clean);
        view.now_left(left, no_reserve(&self.holder, can_clean));
        saved.map_err(refusal)?;
        Ok(policy)
    }

    // What is done. One at a time: `free` was asked while `view` was held.

    fn begin(
        self: &Arc<Self>,
        view: &mut View,
        work: Work,
        task: impl FnOnce(&Self, &Course) -> Done + Send + 'static,
    ) {
        self.begin_within(self.limits.other, view, work, task);
    }
    fn begin_within(
        self: &Arc<Self>,
        limit: Duration,
        view: &mut View,
        work: Work,
        task: impl FnOnce(&Self, &Course) -> Done + Send + 'static,
    ) {
        let scheduled = work.begun_by == BegunBy::Schedule;
        if scheduled && let Err(error) = state::save_begun(&self.holder) {
            // The next daemon would not know that it was told to be quiet.
            tracing::error!("{:?} not begun: {error:#}", work.doing);
            return;
        }
        let course = Arc::new(Course::default());
        view.running = Some(Running {
            work,
            cleans: work.doing == Doing::Cleanup,
            course: Arc::clone(&course),
        });
        view.error = None;
        self.busy.send_replace(true);
        self.deadline.set(limit + self.limits.grace);
        let overdue = Arc::clone(&course);
        let watch = tokio::spawn(async move {
            tokio::time::sleep(limit).await;
            overdue.time_is_over();
            tracing::error!("{work:?} ended after {limit:?}, its limit");
        });
        let watch = watch.abort_handle();
        let storage = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let over = UntilDone(&storage, watch);
            let done = task(&storage, &course);
            course.close();
            storage.publish(done, &course, limit);
            if scheduled {
                storage.ended_by_itself(&course);
            }
            drop(over);
        });
    }
    // After something that the daemon had begun. If a person or its time has ended it, the
    // daemon is quiet from now on.
    fn ended_by_itself(&self, course: &Course) {
        let quiet = course.quiet_after().then(self.clock);
        if quiet.is_some() {
            self.view().quiet_since = quiet;
        }
        state::end_begun(&self.holder, quiet);
    }
    fn progress(&self, doing: Doing) {
        let mut view = self.view();
        if let Some(running) = &mut view.running {
            running.work.doing = doing;
            running.cleans |= doing == Doing::Cleanup;
        }
    }
    // An inventory someone waits for.
    fn measure(&self, standing: &Standing, course: &Course) -> Result<Snapshot> {
        let previous = state::snapshot(&self.holder);
        let (policy, cancel) = (&standing.policy, course.flag());
        let mut snapshot = scan::rescan(self.config(), policy, cancel, previous.as_ref())?;
        if !course.close() {
            scan::stopped(&mut snapshot);
        }
        state::save_snapshot(&self.holder, &mut snapshot, standing.generation)?;
        Ok(snapshot)
    }
    // What a person has looked at, and then an inventory of what is left.
    fn clean_reviewed(
        &self,
        standing: &Standing,
        reviewed: &Snapshot,
        owners: Option<&[PathBuf]>,
        course: &Course,
    ) -> Done {
        let trigger = Trigger::Manual;
        let cleanup = Cleanup {
            owners: owners.map_or(Owners::All, Owners::Only),
            ..Cleanup::live(&self.holder)
        };
        let (limit, at) = (seconds(trigger), (self.clock)());
        match cleanup.run(
            &standing.policy,
            reviewed,
            trigger,
            course.flag(),
            limit,
            at,
        ) {
            Ok(run) => {
                self.progress(Doing::Inventory);
                Done::measured(Some(run), self.measure(standing, course).map(Some))
            }
            Err(error) => Done::measured(None, Err(error)),
        }
    }
    // The inventory that the daemon makes by itself. One that was stopped is not
    // saved: what there is already is about more of the disk.
    fn measure_thoroughly(&self, standing: &Standing, course: &Course) -> Result<Option<Snapshot>> {
        let (policy, cancel) = (&standing.policy, course.flag());
        let mut snapshot = scan::inventory(self.config(), policy, cancel, (self.clock)())?;
        if !course.close() {
            return Ok(None);
        }
        state::save_snapshot(&self.holder, &mut snapshot, standing.generation)?;
        Ok(Some(snapshot))
    }
    fn publish(&self, done: Done, course: &Course, limit: Duration) {
        // Files that hold a few megabytes are read without the lock: nobody else
        // writes them before the work is over.
        let mut now = View::read(&self.holder, (self.clock)(), self.cannot_clean.is_none());
        let saved = |run: &Run| now.history.iter().any(|it| it.id == run.id);
        let mut error = match done.error {
            // Who ended it knows why it did not come to its end.
            Some(_) if course.cancelled() => None,
            Some(error) => {
                tracing::error!("storage work failed: {error:#}");
                Some(match &done.run {
                    Some(run) => after(run, saved(run), &error),
                    None => format!("{error:#}"),
                })
            }
            None => None,
        };
        // Only the history row of the cleanup is missing (full disk). Show it
        // rather than lose it.
        if let Some(run) = done.run
            && !now.history.iter().any(|h| h.id == run.id)
        {
            let ended = ended(&run);
            error.get_or_insert(format!("The cleanup {ended}, but its record was not saved"));
            now.history.insert(0, run);
            now.history.truncate(state::RUNS);
        }
        let mut view = self.view();
        if course.overdue() {
            let minutes = limit.as_secs() / 60;
            error = Some(format!(
                "Ended after {minutes} minutes, the most it may take"
            ));
        }
        view.snapshot = done.snapshot.map(Arc::new).or(now.snapshot);
        view.standing = now.standing;
        view.history = now.history;
        view.now_left(now.leftovers, now.no_reserve);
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
        view.standing = state::policy(&self.holder);
        let standing = view.standing.clone();
        let work = Work {
            doing: Doing::Inventory,
            begun_by: BegunBy::Schedule,
        };
        let limits = self.limits;
        if view.inventory_due(at) {
            self.begin_within(limits.inventory, &mut view, work, move |storage, course| {
                Done::measured(None, storage.measure_thoroughly(&standing, course))
            });
            if view.running.is_some() {
                view.inventory_at = Some(at);
            }
        } else if settled && self.cannot_clean.is_none() && tend::due(&self.holder, at) {
            self.begin(&mut view, work, move |storage, course| {
                let (progress, close) = (|doing| storage.progress(doing), || course.close());
                match tend::tend(&storage.holder, at, course.flag(), &progress, &close) {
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
        running.course.cancel();
        view.cut_short |= running.cleans;
    }
    pub(crate) async fn idle(&self) {
        // It fails when the sender is gone, which is `self`.
        let _ = self.busy.subscribe().wait_for(|busy| !busy).await;
    }
    // Whether the owner wants a last cleanup when the session ends. Not after one that the
    // end has just stopped: another one would go on with what was to end.
    pub(crate) fn may_clean_at_the_end(&self) -> bool {
        let view = self.view();
        let wanted =
            Trigger::Shutdown.permitted(&view.standing.policy) && self.cannot_clean.is_none();
        if wanted && view.cut_short {
            tracing::info!("not cleaned at the end of the session: a cleanup was under way");
        }
        wanted && !view.cut_short
    }
    // The last thing of a session. What permits it is read from the files again.
    pub(crate) fn clean_at_the_end(&self) {
        if !self.may_clean_at_the_end() {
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

// What is kept is where a path leads to, so a link to it keeps it too.
fn where_it_leads(policy: Policy) -> Answer<Policy, Busy> {
    let paths = policy.excluded_projects.iter().map(|path| resolved(path));
    match paths.collect() {
        Ok(excluded_projects) => Ok(Policy {
            excluded_projects,
            ..policy
        }),
        Err(_) => {
            let field = field_name!("excluded_projects");
            let rule = Rule::Form;
            Err(Refused::Invalid { field, rule })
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
mod certain;
#[cfg(test)]
mod tests;
