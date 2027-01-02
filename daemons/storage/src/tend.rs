// Cleanup during the session, which the daemon looks for every few minutes. Most
// looks only read the policy and free space.
use crate::{
    clean::{self, Cleanup, Outcome, Rescan, Terms},
    model::{GIB, Policy, Report as _, Run, Snapshot, Trigger, seconds},
    scan,
    state::{self, Kept, Owner, Standing},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use storage_api::model::Doing;

const HOUSEKEEPING: u64 = 12 * 3600;
// How long pressure waits after a run that found nothing to select, or
// failed; and after one that reclaimed under 1 GiB from what it tried (locks
// held, caches changed, time out), long enough not to measure the disk at
// every look while a build holds the locks.
const BACKOFF: u64 = 3600;
const RETRY: u64 = 15 * 60;
// A pressure run reuses an inventory this recent instead of scanning first.
const RECENT: u64 = 30 * 60;

// When housekeeping last ran and until when pressure waits, so that each run
// knows, also in the next session. Unreadable reads as never: at worst one run too many.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Tending {
    housekept_at: u64,
    backoff_until: u64,
}
// Whether `at` is still before `until`, a point at most `span` ahead. A time
// further ahead was recorded before the clock went back and has expired.
pub(crate) fn waiting(at: u64, until: u64, span: u64) -> bool {
    at < until && until - at <= span
}

// Whether a cleanup is due at `at`.
pub(crate) fn due(holder: &Owner, at: u64) -> bool {
    let tend = Tend {
        cleanup: Cleanup::live(holder),
        at,
        cancel: &AtomicBool::new(false),
        progress: &|_| {},
        close: &|| true,
    };
    tend.due().is_some()
}
// `at` is the time ages, intervals and last use are judged against: now,
// except in tests. `cancel` stops the run at its next step. `close` is asked once, before the
// last inventory is saved: from then on nobody can stop it any more. It says no when somebody
// has.
pub(crate) fn tend(
    holder: &Owner,
    at: u64,
    cancel: &AtomicBool,
    progress: &dyn Fn(Doing),
    close: &dyn Fn() -> bool,
) -> Result<Option<Run>> {
    Tend {
        cleanup: Cleanup::live(holder),
        at,
        cancel,
        progress,
        close,
    }
    .run()
}

struct Tend<'a> {
    cleanup: Cleanup<'a>,
    at: u64,
    cancel: &'a AtomicBool,
    // Told what the run does next, before it does it.
    progress: &'a dyn Fn(Doing),
    close: &'a dyn Fn() -> bool,
}
impl Tend<'_> {
    fn run(&self) -> Result<Option<Run>> {
        let Some((trigger, standing, tending)) = self.due() else {
            return Ok(None);
        };
        let result = match trigger {
            Trigger::Pressure => self.pressure(&standing, tending),
            _ => self.housekeeping(&standing, tending),
        };
        // An attempt that could not run is recorded, unless it was stopped.
        if let Err(error) = &result
            && !self.cancel.load(Ordering::Relaxed)
        {
            clean::failed(self.cleanup.holder, trigger, self.at, error);
        }
        result.map(Some)
    }
    // Which run is due, with the policy and timing it was judged by. Pressure
    // first; an unknown free space is never pressure.
    fn due(&self) -> Option<(Trigger, Standing, Tending)> {
        let (holder, config) = (self.cleanup.holder, self.cleanup.config());
        let standing = state::policy(holder);
        let policy = &standing.policy;
        if !Trigger::Pressure.permitted(policy) {
            return None;
        }
        let tending: Tending = state::read(holder, Kept::Tending)
            .ok()
            .flatten()
            .unwrap_or_default();
        let floor = policy.min_free_gib.saturating_mul(GIB);
        let low = (self.cleanup.available)(&config.home).is_ok_and(|bytes| bytes < floor);
        let trigger = if low && !waiting(self.at, tending.backoff_until, BACKOFF) {
            Trigger::Pressure
        } else if !waiting(
            self.at,
            tending.housekept_at.saturating_add(HOUSEKEEPING),
            HOUSEKEEPING,
        ) {
            Trigger::Housekeeping
        } else {
            return None;
        };
        Some((trigger, standing, tending))
    }
    // Clean towards the target. When the next pressure run may start: an
    // hour on when this one found nothing it could select or failed, a short
    // while on when it reclaimed under 1 GiB (skipped for locks or changes,
    // or out of time), at the next look otherwise. A run that was
    // stopped leaves the timing as it was.
    fn pressure(&self, standing: &Standing, tending: Tending) -> Result<Run> {
        let outcome = self.relieve(standing);
        if self.cancel.load(Ordering::Relaxed) {
            return outcome.map(|outcome| outcome.run);
        }
        let wait = match &outcome {
            Ok(outcome) if outcome.nothing => Some(BACKOFF),
            Ok(outcome) if outcome.run.reclaimed < GIB => Some(RETRY),
            Ok(_) => None,
            Err(_) => Some(BACKOFF),
        };
        if let Some(wait) = wait {
            self.save(Tending {
                backoff_until: self.at + wait,
                ..tending
            });
        }
        outcome.map(|outcome| outcome.run)
    }
    // From the saved inventory while it is recent, measured again once
    // within the run when it falls short, else from a fresh one; measured
    // again afterwards only when something was removed since.
    fn relieve(&self, standing: &Standing) -> Result<Outcome> {
        let recent = state::snapshot(self.cleanup.holder)
            .filter(|s| self.at.saturating_sub(s.scanned_at) <= RECENT);
        let reused = recent.is_some();
        let mut notes = vec![];
        let snapshot = match recent {
            Some(snapshot) => snapshot,
            None => self.inventory(standing, false, &mut notes)?,
        };
        let rescan = |run: &mut Run| self.rescan(standing, run);
        let terms = Terms {
            seconds: seconds(Trigger::Pressure),
            notes,
            rescan: reused.then_some(&rescan as Rescan),
        };
        let outcome = self.clean(&standing.policy, &snapshot, Trigger::Pressure, terms)?;
        if outcome.changed {
            self.refresh(standing);
        }
        Ok(outcome)
    }
    // A fresh inventory for a pressure run to try once more from.
    fn rescan(&self, standing: &Standing, run: &mut Run) -> Option<Snapshot> {
        let mut notes = vec![];
        let fresh = self.inventory(standing, false, &mut notes);
        (self.progress)(Doing::Cleanup);
        for note in notes {
            run.note(note);
        }
        match fresh {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                if !self.cancel.load(Ordering::Relaxed) {
                    run.note(format!("Inventory to try again failed: {error:#}"));
                }
                None
            }
        }
    }
    // What age and budgets select from a fresh inventory; measured again only
    // when something was removed. Recorded as done afterwards, failed or
    // not, so a failing attempt also waits for the next interval; a run
    // that was stopped is done at a later look instead.
    fn housekeeping(&self, standing: &Standing, tending: Tending) -> Result<Run> {
        let result = self.tidy(standing);
        if !self.cancel.load(Ordering::Relaxed) {
            self.save(Tending {
                housekept_at: self.at,
                ..tending
            });
        }
        result
    }
    fn tidy(&self, standing: &Standing) -> Result<Run> {
        let mut notes = vec![];
        let snapshot = self.inventory(standing, false, &mut notes)?;
        let terms = Terms {
            seconds: seconds(Trigger::Housekeeping),
            notes,
            rescan: None,
        };
        let outcome = self.clean(&standing.policy, &snapshot, Trigger::Housekeeping, terms)?;
        if outcome.changed {
            self.refresh(standing);
        }
        Ok(outcome.run)
    }
    fn clean(
        &self,
        policy: &Policy,
        snapshot: &Snapshot,
        trigger: Trigger,
        terms: Terms,
    ) -> Result<Outcome> {
        (self.progress)(Doing::Cleanup);
        (self.cleanup).attempt(policy, snapshot, trigger, self.cancel, self.at, terms)
    }
    // A complete or budget-limited inventory, saved for callers and for
    // the end of the session. A stopped one is neither used nor saved. One that cannot be
    // saved (a full disk, when pressure matters most) is cleaned from as
    // measured, with its band membership, and `notes` says so.
    fn inventory(
        &self,
        standing: &Standing,
        last: bool,
        notes: &mut Vec<String>,
    ) -> Result<Snapshot> {
        let config = self.cleanup.config();
        let activity = self.cleanup.activity;
        let proc = self.cleanup.proc;
        (self.progress)(Doing::Inventory);
        let previous = state::snapshot(self.cleanup.holder);
        // Judged by the run's own clock, never one read later: the cleanup
        // that follows must not be earlier than the scan it cleans from.
        let quick = (scan::Observation::Quick(previous.as_ref()), self.at);
        let policy = &standing.policy;
        let mut snapshot =
            scan::scan_with_activity(config, policy, self.cancel, activity, proc, quick)?;
        let stopped = self.cancel.load(Ordering::Relaxed);
        ensure!(!stopped && (!last || (self.close)()), "Stopped");
        let holder = self.cleanup.holder;
        if let Err(error) = state::save_snapshot(holder, &mut snapshot, standing.generation) {
            notes.push(format!(
                "Inventory not saved: {error:#}; cleaned from the one measured"
            ));
        }
        Ok(snapshot)
    }
    // The cleanup is already recorded; a failed follow-up inventory leaves
    // the previous one for the next run.
    fn refresh(&self, standing: &Standing) {
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let mut notes = vec![];
        let refreshed = self.inventory(standing, true, &mut notes);
        for note in notes {
            tracing::error!("after cleanup: {note}");
        }
        if let Err(error) = refreshed
            && !self.cancel.load(Ordering::Relaxed)
        {
            tracing::error!("inventory after cleanup failed: {error:#}");
        }
    }
    // Best effort: on a full disk this may fail, and the next run repeats
    // the work it would have skipped.
    fn save(&self, tending: Tending) {
        if let Err(error) = state::save(self.cleanup.holder, Kept::Tending, &tending) {
            tracing::error!("{} not saved: {error:#}", Kept::Tending.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cleanup, Doing, Kept, Tend, Tending};
    use crate::clean::{Owners, SHORT};
    use crate::{
        model::{Config, DAY, GIB, Kind, NOTHING_LEFT, Policy, Run, Trigger, now},
        state::made as state,
    };
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::{Path, PathBuf},
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    // Projects each with a small cold node_modules, and the owner's saved
    // policy with automatic cleanup on.
    fn fixture(count: usize) -> (tempfile::TempDir, Config, Vec<PathBuf>) {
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
        let modules = (0..count)
            .map(|i| {
                let project = home.join(format!("Projects/web{i}"));
                fs::create_dir_all(project.join("node_modules/pkg")).unwrap();
                for manifest in ["package.json", "package-lock.json"] {
                    fs::write(project.join(manifest), "{}").unwrap();
                }
                fs::write(project.join("node_modules/pkg/index.js"), "module").unwrap();
                project.join("node_modules")
            })
            .collect();
        (temp, config, modules)
    }
    fn arm(config: &Config) {
        let armed = Policy {
            auto_enabled: true,
            ..Policy::default()
        };
        state::save_policy(config, &armed);
    }
    fn idle(_: Kind) -> bool {
        false
    }
    fn past(deadline: Instant) -> bool {
        Instant::now() >= deadline
    }
    fn low(_: &Path) -> anyhow::Result<u64> {
        Ok(10 * GIB)
    }
    fn plenty(_: &Path) -> anyhow::Result<u64> {
        Ok(500 * GIB)
    }
    fn tend_with(
        config: &Config,
        at: u64,
        available: &dyn Fn(&Path) -> anyhow::Result<u64>,
        expired: &dyn Fn(Instant) -> bool,
    ) -> Option<Run> {
        tend_until(config, at, available, expired, &AtomicBool::new(false))
    }
    thread_local! {
        // What the runs of this test have said they do, in order.
        static PROGRESS: RefCell<Vec<Doing>> = const { RefCell::new(Vec::new()) };
    }
    // `cancel` is what a person or the end of the daemon sets.
    fn tend_until(
        config: &Config,
        at: u64,
        available: &dyn Fn(&Path) -> anyhow::Result<u64>,
        expired: &dyn Fn(Instant) -> bool,
        cancel: &AtomicBool,
    ) -> Option<Run> {
        let holder = state::Owner::assumed(config);
        let cleanup = Cleanup {
            holder: &holder,
            owners: Owners::All,
            activity: &idle,
            expired,
            available,
            proc: Path::new("/proc"),
            slice: Duration::from_secs(2),
            pause: &|| (),
        };
        let tend = Tend {
            cleanup,
            at,
            cancel,
            progress: &|doing| PROGRESS.with_borrow_mut(|told| told.push(doing)),
            close: &|| true,
        };
        tend.run().unwrap()
    }
    fn tend_at(
        config: &Config,
        at: u64,
        available: &dyn Fn(&Path) -> anyhow::Result<u64>,
    ) -> Option<Run> {
        tend_with(config, at, available, &past)
    }
    fn tending(config: &Config) -> Tending {
        state::load(config, Kept::Tending).unwrap_or_default()
    }
    fn history(config: &Config) -> Vec<Run> {
        state::history(config)
    }
    fn present(modules: &Path) -> bool {
        modules.join("pkg/index.js").exists()
    }

    #[test]
    fn nothing_is_measured_or_removed_unless_a_cleanup_is_due() {
        let (_temp, config, modules) = fixture(1);
        let at = now() + 3 * DAY;
        // Off: nothing saved, a configured opt-in, or a corrupt saved policy.
        assert!(tend_at(&config, at, &low).is_none());
        let mut configured = config.clone();
        configured.policy.auto_enabled = true;
        assert!(tend_at(&configured, at, &low).is_none());
        fs::create_dir_all(state::directory(&config)).unwrap();
        fs::write(state::file(&config, Kept::Policy), "{").unwrap();
        assert!(tend_at(&config, at, &low).is_none());
        // On, with space above the floor and housekeeping done an hour ago.
        arm(&config);
        let recent = Tending {
            housekept_at: at - 3600,
            backoff_until: 0,
        };
        state::save(&config, Kept::Tending, &recent);
        assert!(tend_at(&config, at, &plenty).is_none());
        // None of these measured or touched anything.
        assert!(PROGRESS.with_borrow(Vec::is_empty));
        assert!(state::snapshot(&config).is_none());
        assert!(present(&modules[0]));
        assert!(history(&config).is_empty());
        assert_eq!(tending(&config), recent);
    }

    #[test]
    fn pressure_waits_briefly_after_a_shortfall_and_an_hour_only_when_nothing_is_left() {
        let (_temp, config, modules) = fixture(3);
        arm(&config);
        // Inside retention: only free space selects these caches.
        let at = now() + 3 * DAY;
        let recent = Tending {
            housekept_at: at,
            backoff_until: 0,
        };
        state::save(&config, Kept::Tending, &recent);
        // Freeing a cache stands in for 60 GiB: the target of 150 GiB is
        // reached once two of the three are gone.
        let freed = || modules.iter().filter(|m| !present(m)).count() as u64;
        let available = |_: &Path| Ok(30 * GIB + 60 * GIB * freed());
        let run = tend_at(&config, at, &available).unwrap();
        assert_eq!(run.trigger, Trigger::Pressure);
        assert_eq!(freed(), 2, "{run:?}");
        assert_eq!((run.removed, run.skipped), (2, 0));
        assert!(run.details.is_empty(), "{run:?}");
        // Reclaimed under 1 GiB in fact: the next run waits a quarter hour.
        assert_eq!(tending(&config).backoff_until, at + 900);
        assert!(tend_at(&config, at + 600, &low).is_none());
        // It removes the last cache and is still short of the target, which
        // it says; emptied caches are nothing to remove.
        let run = tend_at(&config, at + 901, &low).unwrap();
        assert_eq!((run.removed, run.skipped), (1, 0), "{run:?}");
        assert!(modules.iter().all(|m| !present(m)));
        assert_eq!(run.details, [SHORT]);
        assert_eq!(tending(&config).backoff_until, at + 1801);
        // Nothing left: these wait an hour and keep one row, the latest.
        let start = at + 1801;
        assert_eq!(
            tend_at(&config, start, &low).unwrap().details,
            [NOTHING_LEFT]
        );
        assert_eq!(tending(&config).backoff_until, start + 3600);
        assert!(tend_at(&config, start + 3599, &low).is_none());
        let run = tend_at(&config, start + 3600, &low).unwrap();
        assert_eq!((run.removed, run.details), (0, vec![NOTHING_LEFT.into()]));
        let recorded = history(&config);
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[0].started_at, start + 3600);
        assert!(recorded.iter().all(|r| r.trigger == Trigger::Pressure));
    }

    #[test]
    fn a_reused_inventory_that_falls_short_is_measured_again_within_the_run() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        let at = now() + 3 * DAY;
        // Saved by an earlier run a minute ago, then the cache changed.
        let cancel = AtomicBool::new(false);
        let mut saved = crate::scan::scan(&config, &config.policy, &cancel).unwrap();
        saved.scanned_at = at - 60;
        state::save_snapshot(&config, &saved);
        fs::write(modules[0].join("pkg/new.js"), "installed again").unwrap();
        let available = |_: &Path| Ok(if present(&modules[0]) { 10 } else { 150 } * GIB);
        let run = tend_at(&config, at, &available).unwrap();
        // Refused as changed, then removed from the fresh inventory: one run.
        assert_eq!((run.removed, run.skipped), (2, 1), "{run:?}");
        assert!(run.details[0].ends_with("Artifact changed since scan"));
        assert!(!present(&modules[0]));
        assert_eq!(history(&config).len(), 1);
        let measured = state::snapshot(&config).unwrap();
        assert_ne!(measured.revision, saved.revision);
        // A skip is no reason to wait an hour.
        assert_eq!(tending(&config).backoff_until, at + 900);
    }

    #[test]
    fn a_run_that_was_stopped_neither_waits_nor_counts_as_housekeeping() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        let at = now() + 31 * DAY;
        let before = Tending {
            housekept_at: at - 13 * 3600,
            backoff_until: 0,
        };
        state::save(&config, Kept::Tending, &before);
        for available in [&low as &dyn Fn(&Path) -> anyhow::Result<u64>, &plenty] {
            // SIGTERM arrives while it removes.
            let cancel = AtomicBool::new(false);
            let stop = |_| {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                false
            };
            let run = tend_until(&config, at, available, &stop, &cancel).unwrap();
            assert!(run.cancelled && !run.timed_out, "{run:?}");
            assert!(present(&modules[0]));
            assert_eq!(tending(&config), before);
        }
    }

    #[test]
    fn a_full_disk_does_not_keep_pressure_from_cleaning_what_it_measured() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        let at = now() + 3 * DAY;
        state::FULL.with_borrow_mut(|full| *full = vec!["snapshot.json", "units.json"]);
        let run = tend_at(&config, at, &low).unwrap();
        state::FULL.with_borrow_mut(Vec::clear);
        assert_eq!((run.removed, run.skipped), (1, 0), "{run:?}");
        assert!(run.details[0].starts_with("Inventory not saved"), "{run:?}");
        assert!(!present(&modules[0]));
        assert!(state::snapshot(&config).is_none());
    }

    // A profile built just now with one unit, unused for a month by a clock
    // a month ahead, while the profile itself was used an hour before then;
    // the owner's policy prunes units. The unit's directory.
    fn cold_unit(config: &Config, at: u64) -> PathBuf {
        let profile = config.home.join("Projects/p/target/debug");
        let unit = profile.join("build/pkg/0123456789abcdef");
        for file in ["fingerprint/lib-pkg", "out/libpkg.rlib"] {
            fs::create_dir_all(unit.join(file).parent().unwrap()).unwrap();
            fs::write(unit.join(file), "artifact").unwrap();
        }
        for file in [".cargo-build-lock", ".cargo-lock", "libp.rlib"] {
            fs::write(profile.join(file), "").unwrap();
        }
        let used = std::time::UNIX_EPOCH + Duration::from_secs(at - 3600);
        let file = fs::File::options()
            .write(true)
            .open(profile.join("libp.rlib"));
        let times = fs::FileTimes::new().set_accessed(used);
        file.unwrap().set_times(times).unwrap();
        let pruning = Policy {
            auto_enabled: true,
            units_enabled: true,
            ..Policy::default()
        };
        state::save_policy(config, &pruning);
        unit
    }

    #[test]
    fn a_tend_run_measures_and_cleans_by_one_clock() {
        let (_temp, config, _) = fixture(0);
        let at = now() + 31 * DAY;
        let unit = cold_unit(&config, at);
        // Its inventory judges units at the run's time, not a time read
        // later, so the cleanup is never earlier than the scan it made.
        let run = tend_at(&config, at, &plenty).unwrap();
        assert_eq!(run.trigger, Trigger::Housekeeping);
        assert_eq!((run.removed, run.skipped), (2, 0), "{run:?}");
        assert!(!unit.exists());
        let saved = state::snapshot(&config).unwrap();
        assert_eq!(saved.scanned_at, at);
    }

    #[test]
    fn a_full_disk_does_not_keep_pressure_from_pruning_the_units_it_measured() {
        let (_temp, config, _) = fixture(0);
        let at = now() + 31 * DAY;
        let unit = cold_unit(&config, at);
        state::FULL.with_borrow_mut(|full| *full = vec!["snapshot.json", "units.json"]);
        let run = tend_at(&config, at, &low).unwrap();
        state::FULL.with_borrow_mut(Vec::clear);
        assert_eq!(run.trigger, Trigger::Pressure);
        assert_eq!((run.removed, run.skipped), (2, 0), "{run:?}");
        assert!(run.details[0].starts_with("Inventory not saved"), "{run:?}");
        assert!(!unit.exists());
        assert!(!state::file(&config, Kept::Units).exists());
    }

    #[test]
    fn housekeeping_runs_every_twelve_hours_and_idle_rows_collapse_per_trigger() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        // Past retention: age alone selects it.
        let at = now() + 31 * DAY;
        let run = tend_at(&config, at, &plenty).unwrap();
        assert_eq!((run.trigger, run.removed), (Trigger::Housekeeping, 1));
        // It says what it does next, for whoever asks meanwhile.
        let told = PROGRESS.take();
        assert_eq!(told, [Doing::Inventory, Doing::Cleanup, Doing::Inventory]);
        assert!(!present(&modules[0]));
        assert_eq!(tending(&config).housekept_at, at);
        // Measured again after removing: the emptied cache is usage only.
        let saved = state::snapshot(&config).unwrap();
        assert!(saved.candidates.is_empty(), "{saved:?}");
        assert!(tend_at(&config, at + 11 * 3600, &plenty).is_none());
        let hour = |h: u64| at + h * 3600;
        for h in [13, 26] {
            let run = tend_at(&config, hour(h), &plenty).unwrap();
            assert_eq!((run.trigger, run.removed), (Trigger::Housekeeping, 0));
        }
        assert_eq!(history(&config).len(), 2);
        // An idle pressure row does not replace housekeeping's, and the next
        // idle housekeeping row replaces its own among the newest idle rows.
        assert_eq!(
            tend_at(&config, hour(27), &low).unwrap().trigger,
            Trigger::Pressure
        );
        assert_eq!(history(&config).len(), 3);
        assert!(tend_at(&config, hour(39), &plenty).is_some());
        let triggers: Vec<_> = history(&config).into_iter().map(|r| r.trigger).collect();
        assert_eq!(
            triggers,
            [
                Trigger::Housekeeping,
                Trigger::Pressure,
                Trigger::Housekeeping
            ]
        );
        assert_eq!(history(&config)[0].started_at, hour(39));
    }

    #[test]
    fn a_pressure_run_spends_at_most_ten_minutes_and_one_that_runs_out_waits_briefly() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        let at = now() + 3 * DAY;
        let housekept = Tending {
            housekept_at: at,
            backoff_until: 0,
        };
        state::save(&config, Kept::Tending, &housekept);
        let deadline = Cell::new(None);
        let started = Instant::now();
        let expired = |limit: Instant| {
            deadline.set(Some(limit));
            true
        };
        let run = tend_with(&config, at, &low, &expired).unwrap();
        assert!(run.timed_out && run.removed == 0, "{run:?}");
        let limit = deadline.get().unwrap() - started;
        let cap = Duration::from_secs(600);
        assert!(
            limit >= cap && limit < cap + Duration::from_secs(30),
            "{limit:?}"
        );
        assert!(present(&modules[0]));
        // Out of time is no reason to wait long, and is shown as such.
        assert_eq!(tending(&config).backoff_until, at + 900);
        assert!(tend_at(&config, at + 600, &low).is_none());
        assert!(tend_at(&config, at + 901, &low).is_some());
        assert_eq!(history(&config).len(), 2);
    }
}
