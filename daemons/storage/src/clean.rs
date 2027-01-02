use crate::{
    caches,
    model::{
        Candidate, Config, GIB, Kind, NOTHING_LEFT, Pins, Policy, Reason, Report as _, Run,
        Snapshot, Trigger, now, on_request, replan, revision, seconds, spare, valid,
    },
    scan,
    state::{self, Kept, Owner},
    units::{self, Membership},
};
use anyhow::Result;
use std::{
    cell::OnceCell,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

mod remove;
mod reserve;
mod vault;
use remove::SLICE;
#[cfg(test)]
use remove::fingerprint;
pub(crate) use remove::kept;
use vault::Vault;
pub(crate) use vault::{able, elsewhere, only_look, settle};

// Why there is no room kept for cleaning a full disk, if that is so.
pub(crate) fn no_reserve(holder: &crate::state::Owner) -> Option<String> {
    reserve::Reserve::of(holder).missing()
}

// The cleanup at the end of the session. It uses the last measured plan:
// revalidation is mandatory, and it never walks the whole disk, waits on a scan, or
// widens the measured candidates. An attempt that cannot run is recorded so that it
// can be shown. `at` is the time ages and last use are judged against: now, except
// in tests.
pub(crate) fn shutdown(holder: &Owner, limit: u64, at: u64) -> Result<Option<Run>> {
    let attempt = || -> Result<Option<Run>> {
        // Off, also when anything about the policy is in doubt: nothing to do.
        let policy = state::policy(holder).policy;
        if !Trigger::Shutdown.permitted(&policy) {
            return Ok(None);
        }
        // An unreadable inventory is set aside and means no inventory: this
        // attempt deletes nothing and is recorded as one that could not run.
        let Some(snapshot) = state::read::<Snapshot>(holder, Kept::Snapshot)? else {
            return Ok(None);
        };
        let cancel = AtomicBool::new(false);
        let trigger = Trigger::Shutdown;
        let cleanup = Cleanup::live(holder);
        let run = cleanup.run(&policy, &snapshot, trigger, &cancel, limit, at);
        run.map(Some)
    };
    let result = attempt();
    if let Err(error) = &result {
        failed(holder, Trigger::Shutdown, now(), error);
    }
    result
}
// The row of an attempt that could not run. Nothing was deleted.
pub(crate) fn failed(holder: &Owner, trigger: Trigger, at: u64, error: &anyhow::Error) {
    let run = Run {
        finished_at: now(),
        error: Some(format!("{error:#}")),
        ..Run::begun(revision(), trigger, at)
    };
    if let Err(error) = state::record(holder, &run) {
        tracing::error!("failed cleanup not recorded: {error:#}");
    }
}

// Whose candidates a cleanup may touch: everyone's, or only the owners a
// manual request names (candidate `project` paths).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owners<'a> {
    All,
    Only(&'a [PathBuf]),
}
impl Owners<'_> {
    // Whether a candidate is within this cleanup's reach. Kinds removed only on request
    // are reached only by naming them.
    fn include(self, kind: Kind, project: &Path) -> bool {
        match self {
            Self::All => !on_request(kind),
            Self::Only(owners) => owners.iter().any(|owner| owner == project),
        }
    }
}

// What a cleanup is given besides its plan: how long it may take (capped by
// its trigger's limit), notes from before it started, and, for a pressure run
// cleaning from a reused inventory, a fresh one to try once more from when it
// falls short. The fresh inventory notes its own failures on the run.
pub(crate) type Rescan<'a> = &'a dyn Fn(&mut Run) -> Option<Snapshot>;
#[derive(Default)]
pub(crate) struct Terms<'a> {
    pub(crate) seconds: u64,
    pub(crate) notes: Vec<String>,
    pub(crate) rescan: Option<Rescan<'a>>,
}
// A finished cleanup, and what tend decides the next pressure run by.
pub(crate) struct Outcome {
    pub(crate) run: Run,
    // A pressure run found nothing it could select ("Nothing left to clean").
    pub(crate) nothing: bool,
    // Something was removed after the inventory it last cleaned from.
    pub(crate) changed: bool,
}
impl Outcome {
    fn idle(run: Run) -> Self {
        Self {
            run,
            nothing: false,
            changed: false,
        }
    }
}
// Below its target after trying what it could: the next run tries again.
pub const SHORT: &str = "Free space still below the target";

// What a cleanup consults besides the files themselves, and whose candidates
// it may touch. Tests stand in for each; nothing outside this crate can. Only who
// holds the state can have one, so nothing is removed while another daemon does.
#[derive(Clone, Copy)]
pub(crate) struct Cleanup<'a> {
    pub(crate) holder: &'a Owner,
    pub(crate) owners: Owners<'a>,
    pub(crate) activity: &'a dyn Fn(Kind) -> bool,
    // Whether the time budget is spent; tests stop a removal mid-tree.
    pub(crate) expired: &'a dyn Fn(Instant) -> bool,
    // Available bytes on the filesystem holding home.
    pub(crate) available: &'a dyn Fn(&Path) -> Result<u64>,
    // Where this user's processes are listed; an agent session one of them
    // uses is refused.
    pub(crate) proc: &'a Path,
    // How long a band holds its profile's locks in one go.
    pub(crate) slice: Duration,
    // What it does between two slices, for a build that waits to get in.
    pub(crate) pause: &'a dyn Fn(),
}
fn past(deadline: Instant) -> bool {
    Instant::now() >= deadline
}
fn stopped(cancel: &AtomicBool, expired: &dyn Fn(Instant) -> bool, deadline: Instant) -> bool {
    cancel.load(Ordering::Relaxed) || expired(deadline)
}
fn live_available(home: &Path) -> Result<u64> {
    Ok(scan::space(home)?.available)
}
impl<'a> Cleanup<'a> {
    // The real processes, clock and filesystem.
    pub(crate) fn live(holder: &'a Owner) -> Self {
        Self {
            holder,
            owners: Owners::All,
            activity: &caches::active,
            expired: &past,
            available: &live_available,
            proc: Path::new("/proc"),
            slice: SLICE,
            pause: &remove::pause,
        }
    }
    pub(crate) fn config(&self) -> &'a Config {
        self.holder.config()
    }
    // `limit` in seconds is capped by the trigger's own.
    pub(crate) fn run(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        cancel: &AtomicBool,
        limit: u64,
        at: u64,
    ) -> Result<Run> {
        let terms = Terms {
            seconds: limit,
            ..Terms::default()
        };
        let outcome = self.attempt(policy, snapshot, trigger, cancel, at, terms);
        outcome.map(|outcome| outcome.run)
    }
    // A cleanup on `terms`, and what tend decides its next pressure run by.
    pub(crate) fn attempt(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        cancel: &AtomicBool,
        at: u64,
        terms: Terms,
    ) -> Result<Outcome> {
        self.config().validate()?;
        valid(policy)?;
        let mut run = Run::begun(revision(), trigger, at);
        for note in terms.notes {
            run.note(note);
        }
        if !trigger.permitted(policy) {
            return Ok(Outcome::idle(run));
        }
        let limit = terms.seconds.min(seconds(trigger));
        let deadline = Instant::now() + Duration::from_secs(limit);
        // Pressure stops once space is back at the target, whatever else it
        // selected; a skipped candidate does not stop it.
        let target = trigger == Trigger::Pressure;
        let target = target.then(|| policy.target_free_gib.saturating_mul(GIB));
        let mut pass = Pass::start(self, policy, cancel, deadline, run, target)?;
        pass.finish_earlier();
        self.sweep(&mut pass, snapshot, trigger);
        // A reused inventory may be what fell short: measured again, once.
        if let Some(rescan) = terms.rescan
            && pass.short()
            && let Some(fresh) = rescan(&mut pass.run)
        {
            pass.measured = pass.run.removed;
            self.sweep(&mut pass, &fresh, trigger);
        }
        let nothing = pass.target.is_some() && pass.conclude();
        let changed = pass.run.removed > pass.measured;
        let run = pass.finish();
        Ok(Outcome {
            run,
            nothing,
            changed,
        })
    }
    // One plan of `snapshot`, removed in order. The persisted plan is never
    // permission to expand the displayed selection: age and budgets are
    // recomputed against live free space, then a manual cleanup is
    // intersected with the selected eligible paths. Unknown free space is
    // never pressure. A pressure run still short of its target then goes on
    // to what free space may select beyond the plan.
    fn sweep(&self, pass: &mut Pass, snapshot: &Snapshot, trigger: Trigger) {
        let available = pass.free().unwrap_or(u64::MAX);
        let checked = replan(snapshot, pass.policy, pass.at, trigger, available);
        pass.membership = self.membership(snapshot, &checked);
        let reach = |c: &&Candidate| self.owners.include(c.kind, &c.project);
        let chosen: Vec<_> = (checked.candidates.iter())
            .filter(|c| self.chosen(c, snapshot, trigger))
            .filter(reach)
            .collect();
        let fallback = fallback(&checked, pass, trigger);
        let fallback: Vec<_> = fallback.iter().filter(reach).collect();
        for phase in [chosen, fallback] {
            pass.remove_all(&phase);
            if pass.run.cancelled || pass.met {
                break;
            }
        }
    }
    // Whether the replanned candidate is to be removed. A manual cleanup
    // removes only what is still selected in the reviewed preview, an
    // unattended one what it selected itself. No plan selects a kind removed
    // only on request: naming its owner in a manual request is the selection.
    fn chosen(&self, candidate: &Candidate, reviewed: &Snapshot, trigger: Trigger) -> bool {
        if on_request(candidate.kind) {
            return !trigger.unattended() && !candidate.protected;
        }
        let selected = |c: &Candidate| c.path == candidate.path && c.eligible;
        candidate.eligible && (trigger.unattended() || reviewed.candidates.iter().any(selected))
    }
    // The unit membership of the scan the snapshot's bands come from, only
    // when a band is selected: carried by an inventory just measured, saved
    // or not (a full disk), else the saved one.
    fn membership(&self, snapshot: &Snapshot, checked: &Snapshot) -> Option<Membership> {
        let selected = |c: &Candidate| units::band(c.kind) && c.eligible;
        let scan = snapshot.unit_scan.as_ref()?;
        if !checked.candidates.iter().any(selected) {
            return None;
        }
        let carried = snapshot.membership.as_ref();
        match carried.filter(|membership| membership.revision == scan.revision) {
            Some(membership) => Some(membership.clone()),
            None => state::membership(self.holder, &scan.revision),
        }
    }
}
// What a pressure run goes on to once its plan is done: the candidates free
// space may select that the plan left, oldest last use first, as selected for
// space. A profile whose band is selected is left to its band, which changes
// it. Other triggers never select by space.
fn fallback(checked: &Snapshot, pass: &Pass, trigger: Trigger) -> Vec<Candidate> {
    if trigger != Trigger::Pressure {
        return vec![];
    }
    let pruned: HashSet<&Path> = (checked.candidates.iter())
        .filter(|c| c.eligible && units::band(c.kind))
        .filter_map(|c| units::profile_of(&c.path, c.kind))
        .collect();
    let left = |c: &&Candidate| {
        !c.eligible
            && spare(c, pass.policy, &pass.pins, pass.at)
            && !pruned.contains(c.path.as_path())
    };
    let selected = |c: &Candidate| Candidate {
        eligible: true,
        reason: Reason::DiskSpaceLow,
        ..c.clone()
    };
    checked
        .candidates
        .iter()
        .filter(left)
        .map(selected)
        .collect()
}

// Progress and history are reports, never deletion instructions. Failing to
// write them (a full disk is exactly when cleanup matters) must not stop the
// cleanup or turn its result into an error; the returned run says so.
struct Checkpoint<'a> {
    holder: &'a Owner,
    // False when an earlier run's checkpoint could not be recovered: keep it
    // for a later recovery rather than overwrite or delete it.
    owned: bool,
    failed: bool,
}
impl Checkpoint<'_> {
    fn save(&mut self, run: &mut Run) {
        if !self.owned {
            return;
        }
        if let Err(error) = state::save(self.holder, Kept::Running, run)
            && !std::mem::replace(&mut self.failed, true)
        {
            tracing::error!("cleanup checkpoint not saved: {error:#}");
            run.note(format!("Progress checkpoint not saved: {error:#}"));
        }
    }
    fn finish(self, run: &mut Run) {
        let holder = self.holder;
        match state::record(holder, run) {
            Ok(()) => {
                if self.owned
                    && let Err(error) = state::forget(holder, Kept::Running)
                {
                    // Recovery recognizes the recorded id; no duplicate row.
                    tracing::error!("cleanup checkpoint not removed: {error:#}");
                }
            }
            Err(error) => {
                tracing::error!("cleanup history not saved: {error:#}");
                run.note(format!("History not saved: {error:#}"));
                // Leave the final result for recovery. If even that fails,
                // drop the older progress rather than have recovery report
                // this finished run as interrupted with a lower bound.
                if self.owned && state::save(holder, Kept::Running, run).is_err() {
                    let _ = state::forget(holder, Kept::Running);
                }
            }
        }
    }
}

// One cleanup in progress: its limits, its report, and the place where removals happen.
struct Pass<'a> {
    config: &'a Config,
    policy: &'a Policy,
    owners: Owners<'a>,
    activity: &'a dyn Fn(Kind) -> bool,
    expired: &'a dyn Fn(Instant) -> bool,
    available: &'a dyn Fn(&Path) -> Result<u64>,
    proc: &'a Path,
    slice: Duration,
    pause: &'a dyn Fn(),
    // This user's processes, as they were when this cleanup first needed to know.
    processes: OnceCell<caches::Processes>,
    cancel: &'a AtomicBool,
    deadline: Instant,
    // The free space a pressure run works towards; None for other triggers.
    target: Option<u64>,
    // Whether it was found reached; unknown free space counts as reached.
    met: bool,
    // `run.removed` when the inventory it cleans from was measured.
    measured: usize,
    // The Cargo registry's locks, while its crates are removed.
    registry: Option<Vec<caches::NativeLock>>,
    // The time the cleanup plans for; ages and last use are judged against it.
    at: u64,
    run: Run,
    checkpoint: Checkpoint<'a>,
    vault: Vault,
    // What the owner keeps, where that is now.
    pins: Pins,
    // Which units each band of the cleaned snapshot holds, when saved.
    membership: Option<Membership>,
}
impl<'a> Pass<'a> {
    fn start(
        cleanup: &Cleanup<'a>,
        policy: &'a Policy,
        cancel: &'a AtomicBool,
        deadline: Instant,
        run: Run,
        target: Option<u64>,
    ) -> Result<Self> {
        let holder = cleanup.holder;
        let vault = Vault::open(holder, &run.id)?;
        let mut pass = Self {
            config: holder.config(),
            policy,
            owners: cleanup.owners,
            activity: cleanup.activity,
            expired: cleanup.expired,
            available: cleanup.available,
            proc: cleanup.proc,
            slice: cleanup.slice,
            pause: cleanup.pause,
            processes: OnceCell::new(),
            cancel,
            deadline,
            target,
            met: false,
            measured: 0,
            registry: None,
            at: run.started_at,
            run,
            checkpoint: Checkpoint {
                holder,
                owned: true,
                failed: false,
            },
            vault,
            pins: Pins::of(policy),
            membership: None,
        };
        if let Err(error) = state::recover(holder) {
            pass.checkpoint.owned = false;
            pass.run.note(format!(
                "An earlier interrupted cleanup is not yet recorded: {error:#}"
            ));
        }
        pass.save_progress();
        Ok(pass)
    }
    fn stop(&self) -> bool {
        stopped(self.cancel, self.expired, self.deadline)
    }
    // Whether a pressure run's actual free space has reached its target.
    // Unknown counts as reached: without it, pressure has no reason to go on.
    fn reached(&mut self) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        self.met = self.met || self.free().is_none_or(|available| available >= target);
        self.met
    }
    // A pressure run still below its target, with time left.
    fn short(&mut self) -> bool {
        self.target.is_some() && !self.run.cancelled && !self.stop() && !self.reached()
    }
    // How a pressure run ended, noted: with nothing it could remove (it
    // removed and skipped nothing), or still short of the target. Whether it
    // found nothing.
    fn conclude(&mut self) -> bool {
        let (run, met) = (&self.run, self.met);
        let nothing = run.removed == 0 && run.skipped == 0 && !met && !run.cancelled;
        if nothing {
            self.run.note(NOTHING_LEFT.into());
        } else if self.short() {
            self.run.note(SHORT.into());
        }
        nothing
    }
    // Live free space, or None, noted once on the run.
    fn free(&mut self) -> Option<u64> {
        const UNAVAILABLE: &str = "Free space unavailable";
        let read = (self.available)(&self.config.home)
            .map_err(|error| format!("{UNAVAILABLE}: {error:#}"));
        if let Err(message) = &read
            && !self.run.details.iter().any(|d| d.starts_with(UNAVAILABLE))
        {
            self.run.note(message.clone());
        }
        read.ok()
    }
    fn save_progress(&mut self) {
        self.checkpoint.save(&mut self.run);
    }
    fn finish(self) -> Run {
        let Self {
            cancel,
            mut run,
            checkpoint,
            ..
        } = self;
        run.timed_out = run.cancelled && !cancel.load(Ordering::Relaxed);
        run.finished_at = now();
        checkpoint.finish(&mut run);
        run
    }
    // What an earlier cleanup has taken out of a cache and not deleted to the end. It was
    // compared with what was measured and is in no cache any more, but it still is whose it
    // was, and what it was. A pressure run does it while space is short.
    fn finish_earlier(&mut self) {
        if !self.vault.has_left() || self.stop() || self.reached() {
            return;
        }
        match self.finish_leftovers() {
            Ok(whole) => self.run.cancelled |= !whole,
            Err(error) => {
                self.run
                    .note(format!("What an earlier cleanup has left: {error:#}"));
            }
        }
    }
    // A removal that failed. False when it had already deleted something.
    fn refused(&mut self, path: &Path, before: usize, error: &anyhow::Error) -> bool {
        self.run.skipped += 1;
        if self.run.removed == before {
            return true;
        }
        // Changed underneath the removal: something is using it. The next scan measures
        // what is left of it.
        self.run.partial.push(path.into());
        self.run.note(format!(
            "{}: partially removed, then {error:#}",
            path.display()
        ));
        false
    }
    // Each candidate in order, until stopped or at a pressure run's target.
    // The Cargo registry's crates go together where the first comes, under
    // one taking of its locks.
    fn remove_all(&mut self, candidates: &[&Candidate]) {
        let mut registry = false;
        for candidate in candidates {
            if self.stop() {
                self.run.cancelled = true;
                return;
            }
            if self.reached() {
                return;
            }
            if candidate.kind != Kind::CargoRegistry {
                self.clean(candidate);
            } else if !std::mem::replace(&mut registry, true) {
                let crates = candidates.iter().filter(|c| c.kind == Kind::CargoRegistry);
                self.clean_registry(crates);
            }
        }
    }
    // Crates of the Cargo registry, holding its two package-cache locks for
    // all of them and for no longer. Locks Cargo holds skip every crate,
    // counted in one note rather than one each.
    fn clean_registry<'c>(&mut self, crates: impl Iterator<Item = &'c &'c Candidate>) {
        let home = &self.config.home;
        let locks = match caches::native_locks(Kind::CargoRegistry, home, home) {
            Ok(locks) => locks,
            Err(error) => {
                let count = crates.count();
                self.run.skipped += count;
                self.run.note(format!(
                    "Cargo registry: {count} crates skipped, its locks are taken: {error}"
                ));
                return;
            }
        };
        self.registry = Some(locks);
        for candidate in crates {
            if self.stop() || self.reached() {
                break;
            }
            self.clean(candidate);
        }
        self.registry = None;
    }
    fn clean(&mut self, candidate: &Candidate) {
        let path = &candidate.path;
        if !caches::recognized(self.config, candidate) || self.pins.hold(path) {
            self.run.skipped += 1;
            self.run
                .note(format!("Preserved unrecognized path {}", path.display()));
            return;
        }
        if units::band(candidate.kind) {
            self.prune(candidate);
        } else {
            self.clean_whole(candidate);
        }
        self.run.cancelled |= self.stop();
        self.vault.keep_room();
        self.save_progress();
    }
    fn clean_whole(&mut self, candidate: &Candidate) {
        let path = &candidate.path;
        let before = self.run.removed;
        match self.remove(candidate) {
            Ok(removal) if removal.complete || !removal.changed => {}
            Ok(_) => {
                self.run.partial.push(path.clone());
                self.run.note(format!(
                    "{}: partially removed when cleanup stopped; what was taken out waits for \
                     the next cleanup that may have it, and what is left in its place waits for \
                     the next scan",
                    path.display()
                ));
            }
            Err(error) => {
                if self.refused(path, before, &error) {
                    self.run.note(format!("{}: {error:#}", path.display()));
                }
            }
        }
    }
    // A band: each cold unit its scan listed, removed alone under the
    // profile's locks. A unit that fails a check is skipped and the band goes
    // on. The next scan lists what is left.
    fn prune(&mut self, band: &Candidate) {
        let shown = band.path.display().to_string();
        match self.prune_units(band) {
            Ok(pruned) if pruned.skipped > 0 || pruned.yielded.is_some() => {
                self.run.skipped += 1;
                let mut note = format!(
                    "{shown}: removed {} of {} units",
                    pruned.removed, pruned.listed
                );
                if let Some(first) = &pruned.first {
                    note.push_str(&format!(", skipped {}; first: {first}", pruned.skipped));
                }
                if let Some(why) = &pruned.yielded {
                    note.push_str(&format!("; then yielded the profile to a build: {why}"));
                }
                self.run.note(note);
            }
            Ok(_) => {}
            Err(error) => {
                self.run.skipped += 1;
                self.run.note(format!("{shown}: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests;
