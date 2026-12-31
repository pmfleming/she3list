use crate::{
    caches::{self, CARGO_REGISTRY},
    model::{
        Candidate, Config, DISK_SPACE_LOW, GIB, Interrupted, NOTHING_LEFT, Policy, Run, Snapshot,
        Trigger, now, now_ns, on_request, replan, revision, spare,
    },
    scan, state,
    units::{self, Membership},
};
use anyhow::Result;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

mod remove;
pub(crate) use remove::kept;
use remove::{Expect, SLICE, Stale};
#[cfg(test)]
use remove::{ParentDirectory, fingerprint};

// The shutdown worker. Uses the last measured plan: revalidation is mandatory;
// shutdown never walks the whole disk, waits on a scan, or widens the measured
// candidates. An attempt that cannot run is recorded so the panel can show it.
// `at` is the time ages and last use are judged against: now, except in tests.
pub fn shutdown(config: &Config, seconds: u64, at: u64) -> Result<Option<Run>> {
    let attempt = || -> Result<Option<Run>> {
        // Off (including an unreadable policy): nothing to do, nothing locked.
        if !Trigger::Shutdown.permitted(&state::policy(config, state::Access::Shared)) {
            return Ok(None);
        }
        let _exclusive = state::lock(config)?;
        let _announced = state::announce(config, state::Activity::Cleanup);
        let policy = state::policy(config, state::Access::Locked);
        if !Trigger::Shutdown.permitted(&policy) {
            return Ok(None);
        }
        // An unreadable inventory is set aside and means no inventory: this
        // attempt deletes nothing and is recorded as one that could not run.
        let Some(snapshot) =
            state::read::<Snapshot>(&state::file(config, state::SNAPSHOT), state::Access::Locked)?
        else {
            return Ok(None);
        };
        let cancel = AtomicBool::new(false);
        clean_locked(
            config,
            &policy,
            &snapshot,
            Trigger::Shutdown,
            &cancel,
            seconds,
            at,
        )
        .map(Some)
    };
    let result = attempt();
    // Best effort, and only while no other operation owns the history.
    if let Err(error) = &result
        && let Ok(Some(_exclusive)) = state::try_lock(config)
    {
        let at = now();
        let _ = state::record(
            config,
            &Run {
                started_at: at,
                finished_at: at,
                trigger: Trigger::Shutdown.name().into(),
                error: format!("{error:#}"),
                ..Default::default()
            },
        );
    }
    result
}

pub fn clean(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: Trigger,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    let _exclusive = state::lock(config)?;
    let _announced = state::announce(config, state::Activity::Cleanup);
    clean_locked(config, policy, snapshot, trigger, cancel, seconds, at)
}

// The caller owns the operation lock through cleanup and its follow-up scan.
// `seconds` is capped by the trigger's own limit.
pub(crate) fn clean_locked(
    config: &Config,
    policy: &Policy,
    snapshot: &Snapshot,
    trigger: Trigger,
    cancel: &AtomicBool,
    seconds: u64,
    at: u64,
) -> Result<Run> {
    Cleanup::live(config).run(policy, snapshot, trigger, cancel, seconds, at)
}

// Whose candidates a cleanup may touch: everyone's, or only the owners a
// manual request names (candidate `project` paths).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Owners<'a> {
    All,
    Only(&'a [PathBuf]),
}
impl Owners<'_> {
    // Whether a candidate or interrupted marker is within this cleanup's
    // reach. Kinds removed only on request are reached only by naming them.
    fn include(self, kind: &str, project: &Path) -> bool {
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
// it may touch. Tests stand in for each; nothing outside this crate can.
#[derive(Clone, Copy)]
pub(crate) struct Cleanup<'a> {
    pub(crate) config: &'a Config,
    pub(crate) owners: Owners<'a>,
    pub(crate) activity: &'a dyn Fn(&str) -> bool,
    // Whether the time budget is spent; tests stop a removal mid-tree.
    pub(crate) expired: &'a dyn Fn(Instant) -> bool,
    // Available bytes on the filesystem holding home.
    pub(crate) available: &'a dyn Fn(&Path) -> Result<u64>,
    // Where this user's processes are listed; an agent session one of them
    // uses is refused.
    pub(crate) proc: &'a Path,
    // How long a band holds its profile's locks in one go.
    pub(crate) slice: Duration,
}
fn past(deadline: Instant) -> bool {
    Instant::now() >= deadline
}
fn live_available(home: &Path) -> Result<u64> {
    Ok(scan::space(home)?.available)
}
impl<'a> Cleanup<'a> {
    // The real processes, clock and filesystem.
    pub(crate) fn live(config: &'a Config) -> Self {
        Self {
            config,
            owners: Owners::All,
            activity: &caches::active,
            expired: &past,
            available: &live_available,
            proc: Path::new("/proc"),
            slice: SLICE,
        }
    }
    pub(crate) fn run(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        cancel: &AtomicBool,
        seconds: u64,
        at: u64,
    ) -> Result<Run> {
        let terms = Terms {
            seconds,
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
        self.config.validate()?;
        policy.validate()?;
        let mut run = Run {
            id: revision(),
            started_at: at,
            trigger: trigger.name().into(),
            ..Default::default()
        };
        for note in terms.notes {
            run.note(note);
        }
        if !trigger.permitted(policy) {
            return Ok(Outcome::idle(run));
        }
        let seconds = terms.seconds.min(trigger.seconds());
        let deadline = Instant::now() + Duration::from_secs(seconds);
        // Pressure stops once space is back at the target, whatever else it
        // selected; a skipped candidate does not stop it.
        let target = trigger == Trigger::Pressure;
        let target = target.then(|| policy.target_free_gib.saturating_mul(GIB));
        let mut pass = Pass::start(self, policy, cancel, deadline, run, target);
        let resuming = pass.resume(self.owners);
        self.sweep(&mut pass, snapshot, trigger, &resuming);
        // A reused inventory may be what fell short: measured again, once.
        if let Some(rescan) = terms.rescan
            && pass.short()
            && let Some(fresh) = rescan(&mut pass.run)
        {
            pass.measured = pass.run.removed;
            self.sweep(&mut pass, &fresh, trigger, &resuming);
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
    fn sweep(&self, pass: &mut Pass, snapshot: &Snapshot, trigger: Trigger, resuming: &[PathBuf]) {
        let available = pass.free().unwrap_or(u64::MAX);
        let checked = replan(snapshot, pass.policy, pass.at, trigger, available);
        pass.membership = self.membership(snapshot, &checked);
        let reach = |c: &&Candidate| {
            !resuming.iter().any(|path| c.path.starts_with(path))
                && self.owners.include(&c.kind, &c.project)
        };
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
        if on_request(&candidate.kind) {
            return !trigger.unattended() && !candidate.protected;
        }
        let selected = |c: &Candidate| c.path == candidate.path && c.eligible;
        candidate.eligible && (trigger.unattended() || reviewed.candidates.iter().any(selected))
    }
    // The unit membership of the scan the snapshot's bands come from, only
    // when a band is selected: carried by an inventory just measured, saved
    // or not (a full disk), else the saved one.
    fn membership(&self, snapshot: &Snapshot, checked: &Snapshot) -> Option<Membership> {
        let selected = |c: &Candidate| units::band(&c.kind) && c.eligible;
        let scan = snapshot.unit_scan.as_ref()?;
        if !checked.candidates.iter().any(selected) {
            return None;
        }
        let carried = snapshot.membership.as_ref();
        match carried.filter(|membership| membership.revision == scan.revision) {
            Some(membership) => Some(membership.clone()),
            None => state::membership(self.config, &scan.revision),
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
        .filter(|c| c.eligible && units::band(&c.kind))
        .filter_map(|c| units::profile_of(&c.path, &c.kind))
        .collect();
    let left = |c: &&Candidate| {
        !c.eligible && spare(c, pass.policy, pass.at) && !pruned.contains(c.path.as_path())
    };
    let selected = |c: &Candidate| Candidate {
        eligible: true,
        reason: DISK_SPACE_LOW.into(),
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
struct Checkpoint {
    path: PathBuf,
    // False when an earlier run's checkpoint could not be recovered: keep it
    // for a later recovery rather than overwrite or delete it.
    owned: bool,
    failed: bool,
}
impl Checkpoint {
    fn save(&mut self, run: &mut Run) {
        if !self.owned {
            return;
        }
        if let Err(error) = state::save(&self.path, run)
            && !std::mem::replace(&mut self.failed, true)
        {
            eprintln!("storage-daemon: cleanup checkpoint not saved: {error:#}");
            run.note(format!("Progress checkpoint not saved: {error:#}"));
        }
    }
    fn finish(self, config: &Config, run: &mut Run) {
        match state::record(config, run) {
            Ok(()) => {
                if self.owned
                    && let Err(error) = state::remove_if_present(&self.path)
                {
                    // Recovery recognizes the recorded id; no duplicate row.
                    eprintln!("storage-daemon: cleanup checkpoint not removed: {error:#}");
                }
            }
            Err(error) => {
                eprintln!("storage-daemon: cleanup history not saved: {error:#}");
                run.note(format!("History not saved: {error:#}"));
                // Leave the final result for recovery. If even that fails,
                // drop the older progress rather than have recovery report
                // this finished run as interrupted with a lower bound.
                if self.owned && state::save(&self.path, run).is_err() {
                    let _ = state::remove_if_present(&self.path);
                }
            }
        }
    }
}

// One cleanup in progress: its limits, its report and the interrupted caches
// it leaves for the next cleanup.
struct Pass<'a> {
    config: &'a Config,
    policy: &'a Policy,
    activity: &'a dyn Fn(&str) -> bool,
    expired: &'a dyn Fn(Instant) -> bool,
    available: &'a dyn Fn(&Path) -> Result<u64>,
    proc: &'a Path,
    slice: Duration,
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
    checkpoint: Checkpoint,
    pending: Vec<Interrupted>,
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
    ) -> Self {
        let config = cleanup.config;
        let mut pass = Self {
            config,
            policy,
            activity: cleanup.activity,
            expired: cleanup.expired,
            available: cleanup.available,
            proc: cleanup.proc,
            slice: cleanup.slice,
            cancel,
            deadline,
            target,
            met: false,
            measured: 0,
            registry: None,
            at: run.started_at,
            run,
            checkpoint: Checkpoint {
                path: state::checkpoint(config),
                owned: true,
                failed: false,
            },
            pending: vec![],
            membership: None,
        };
        if let Err(error) = state::recover(config) {
            pass.checkpoint.owned = false;
            pass.run.note(format!(
                "An earlier interrupted cleanup is not yet recorded: {error:#}"
            ));
        }
        pass.save_progress();
        pass.pending = match state::interrupted(config) {
            Ok(pending) => pending,
            Err(error) => {
                pass.run
                    .note(format!("Interrupted cleanups unavailable: {error:#}"));
                vec![]
            }
        };
        pass
    }
    fn stop(&self) -> bool {
        self.cancel.load(Ordering::Relaxed) || (self.expired)(self.deadline)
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
    fn persist(&mut self) -> bool {
        let result = state::save_interrupted(self.config, &self.pending);
        if let Err(error) = &result {
            self.run
                .note(format!("Interrupted cleanups not saved: {error:#}"));
        }
        result.is_ok()
    }
    fn finish(self) -> Run {
        let Self {
            config,
            cancel,
            mut run,
            checkpoint,
            ..
        } = self;
        run.timed_out = run.cancelled && !cancel.load(Ordering::Relaxed);
        run.finished_at = now();
        checkpoint.finish(config, &mut run);
        run
    }
    // A removal that failed. False when it had already unlinked something.
    fn refused(&mut self, path: &Path, before: usize, error: &anyhow::Error) -> bool {
        self.run.skipped += 1;
        if self.run.removed == before {
            return true;
        }
        // Changed underneath the removal: something is using it. Never
        // resumed; the next scan measures it again.
        self.run.partial.push(path.into());
        self.run.note(format!(
            "{}: partially removed, then {error}",
            path.display()
        ));
        false
    }
    // Finish what an earlier run left half-deleted before anything else: a
    // partial node_modules or Gradle cache is broken, and the unlinks made it
    // look freshly written, so a scan would protect it as warm. Only markers
    // within this cleanup's reach (see Owners) are touched; every other one
    // is kept exactly as it was. Returns every marked path, so that none is
    // cleaned afresh.
    fn resume(&mut self, owners: Owners) -> Vec<PathBuf> {
        let markers = std::mem::take(&mut self.pending);
        let resuming: Vec<PathBuf> = markers.iter().map(|m| m.path.clone()).collect();
        let mut touched = false;
        for marker in markers {
            if !owners.include(&marker.kind, &marker.project) {
                self.pending.push(marker);
                continue;
            }
            touched = true;
            if self.stop() {
                self.run.cancelled = true;
                self.pending.push(marker);
                continue;
            }
            if let Some(kept) = self.finish_interrupted(marker) {
                self.pending.push(kept);
            }
            self.run.cancelled |= self.stop();
        }
        if touched {
            self.persist();
            self.save_progress();
        }
        resuming
    }
    // The marker to keep for a later cleanup, if any.
    fn finish_interrupted(&mut self, marker: Interrupted) -> Option<Interrupted> {
        let candidate = marker.candidate();
        let shown = marker.path.display().to_string();
        if !caches::resumable(self.config, &candidate) || self.policy.pins(&marker.path) {
            self.run.note(format!(
                "{shown}: no longer a recognized, unpinned cache; left as is"
            ));
            return None;
        }
        let before = self.run.removed;
        match self.remove(&candidate, Expect::Resume(&marker)) {
            Ok(removal) if removal.complete => {
                self.run.resumed.push(marker.path);
                None
            }
            Ok(removal) => {
                self.run.partial.push(marker.path.clone());
                self.run.note(format!(
                    "{shown}: still partially removed; continuing at the next cleanup"
                ));
                Some(if removal.changed {
                    Interrupted {
                        at_ns: now_ns(),
                        ..marker
                    }
                } else {
                    marker
                })
            }
            Err(error) if error.is::<Stale>() => {
                self.run.note(format!("{shown}: {error}; left as is"));
                None
            }
            Err(error) => self.refused(&marker.path, before, &error).then(|| {
                self.run
                    .note(format!("{shown}: completion deferred: {error}"));
                marker
            }),
        }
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
            if candidate.kind != CARGO_REGISTRY {
                self.clean(candidate);
            } else if !std::mem::replace(&mut registry, true) {
                let crates = candidates.iter().filter(|c| c.kind == CARGO_REGISTRY);
                self.clean_registry(crates);
            }
        }
    }
    // Crates of the Cargo registry, holding its two package-cache locks for
    // all of them and for no longer. Locks Cargo holds skip every crate,
    // counted in one note rather than one each.
    fn clean_registry<'c>(&mut self, crates: impl Iterator<Item = &'c &'c Candidate>) {
        let home = &self.config.home;
        let locks = match caches::native_locks(CARGO_REGISTRY, home, home) {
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
        if !caches::recognized(self.config, candidate) || self.policy.pins(path) {
            self.run.skipped += 1;
            self.run
                .note(format!("Preserved unrecognized path {}", path.display()));
            return;
        }
        if units::band(&candidate.kind) {
            self.prune(candidate);
        } else {
            self.clean_whole(candidate);
        }
        self.run.cancelled |= self.stop();
        self.save_progress();
    }
    fn clean_whole(&mut self, candidate: &Candidate) {
        let path = &candidate.path;
        let before = self.run.removed;
        match self.remove(candidate, Expect::Measured(candidate.fingerprint)) {
            Ok(removal) if removal.complete || !removal.changed => {}
            Ok(removal) => {
                self.run.partial.push(path.clone());
                let resumable = self.pending.len() < 64 && {
                    self.pending.push(Interrupted::new(candidate, removal.root));
                    self.persist()
                };
                let next = if resumable {
                    "it is finished first at the next cleanup"
                } else {
                    "it waits for a later scan"
                };
                self.run.note(format!(
                    "{}: partially removed when cleanup stopped; {next}",
                    path.display()
                ));
            }
            Err(error) => {
                if self.refused(path, before, &error) {
                    self.run.note(format!("{}: {error}", path.display()));
                }
            }
        }
    }
    // A band: each cold unit its scan listed, removed alone under the
    // profile's locks. A unit that fails a check is skipped and the band goes
    // on. Nothing is ever resumed: the next scan lists what is left.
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
