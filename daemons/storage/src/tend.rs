// Cleanup while the machine runs, started by a system timer every few
// minutes. Most runs only read the policy and free space and exit.
use crate::{
    clean::Cleanup,
    model::{Config, GIB, Policy, Run, Snapshot, Trigger, now},
    scan,
    state::{self, Access},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

const HOUSEKEEPING: u64 = 12 * 3600;
const BACKOFF: u64 = 3600;
// A pressure run reuses an inventory this recent instead of scanning first.
const RECENT: u64 = 30 * 60;
const TENDING: &str = "tend.json";

// When housekeeping last ran and until when pressure waits, so that each run
// of the oneshot knows. Unreadable reads as never: at worst one run too many.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Tending {
    housekept_at: u64,
    backoff_until: u64,
}
// Whether `at` is still before `until`, a point at most `span` ahead. A time
// further ahead was recorded before the clock went back and has expired.
fn waiting(at: u64, until: u64, span: u64) -> bool {
    at < until && until - at <= span
}

// `at` is the time ages, intervals and last use are judged against: now,
// except in tests. `cancel` stops the run as systemd's stop does.
pub fn tend(config: &Config, at: u64, cancel: &AtomicBool) -> Result<Option<Run>> {
    Tend {
        cleanup: Cleanup::live(config),
        at,
        cancel,
    }
    .run()
}

struct Tend<'a> {
    cleanup: Cleanup<'a>,
    at: u64,
    cancel: &'a AtomicBool,
}
impl Tend<'_> {
    fn run(&self) -> Result<Option<Run>> {
        let config = self.cleanup.config;
        // Without the lock first: almost every run ends here.
        if self.due(Access::Shared).is_none() {
            return Ok(None);
        }
        // Yield to any inventory or cleanup already running.
        let Some(_exclusive) = state::try_lock(config)? else {
            return Ok(None);
        };
        let Some((trigger, policy, tending)) = self.due(Access::Locked) else {
            return Ok(None);
        };
        // Each phase below names itself for the panel.
        let _announced = state::announce(config, state::Activity::Inventory);
        let result = match trigger {
            Trigger::Pressure => self.pressure(&policy, tending),
            _ => self.housekeeping(&policy, tending),
        };
        // An attempt that could not run is recorded, unless it was stopped.
        if let Err(error) = &result
            && !self.cancel.load(Ordering::Relaxed)
        {
            let failed = Run {
                started_at: self.at,
                finished_at: now(),
                trigger: trigger.name().into(),
                error: format!("{error:#}"),
                ..Default::default()
            };
            if let Err(error) = state::record(config, &failed) {
                eprintln!("storage-daemon: tend failure not recorded: {error:#}");
            }
        }
        result.map(Some)
    }
    // Which run is due, with the policy and timing it was judged by. Pressure
    // first; an unknown free space is never pressure.
    fn due(&self, access: Access) -> Option<(Trigger, Policy, Tending)> {
        let config = self.cleanup.config;
        let policy = state::policy(config, access);
        if !Trigger::Pressure.permitted(&policy) {
            return None;
        }
        let tending: Tending = state::read(&state::file(config, TENDING), access)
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
        Some((trigger, policy, tending))
    }
    // Clean towards the target, then measure again. Anything but a run that
    // reclaimed at least 1 GiB, failures included, waits an hour.
    fn pressure(&self, policy: &Policy, tending: Tending) -> Result<Run> {
        let outcome = self.relieve(policy);
        if !outcome.as_ref().is_ok_and(|run| run.reclaimed >= GIB) {
            self.save(Tending {
                backoff_until: self.at + BACKOFF,
                ..tending
            });
        }
        outcome
    }
    fn relieve(&self, policy: &Policy) -> Result<Run> {
        let config = self.cleanup.config;
        let recent = state::snapshot(config, Access::Locked)
            .filter(|s| self.at.saturating_sub(s.scanned_at) <= RECENT);
        let snapshot = match recent {
            Some(snapshot) => snapshot,
            None => self.inventory(policy)?,
        };
        let run = self.clean(policy, &snapshot, Trigger::Pressure)?;
        self.refresh(policy);
        Ok(run)
    }
    // What age and budgets select from a fresh inventory; measured again only
    // when something was removed. Recorded first, so a failing attempt also
    // waits for the next interval.
    fn housekeeping(&self, policy: &Policy, tending: Tending) -> Result<Run> {
        self.save(Tending {
            housekept_at: self.at,
            ..tending
        });
        let snapshot = self.inventory(policy)?;
        let run = self.clean(policy, &snapshot, Trigger::Housekeeping)?;
        if run.removed > 0 {
            self.refresh(policy);
        }
        Ok(run)
    }
    fn clean(&self, policy: &Policy, snapshot: &Snapshot, trigger: Trigger) -> Result<Run> {
        let seconds = trigger.seconds();
        state::declare(self.cleanup.config, state::Activity::Cleanup);
        (self.cleanup).run(policy, snapshot, trigger, self.cancel, seconds, self.at)
    }
    // A complete or budget-limited inventory, saved for the panel and
    // shutdown. A stopped one is neither used nor saved.
    fn inventory(&self, policy: &Policy) -> Result<Snapshot> {
        let config = self.cleanup.config;
        let activity = self.cleanup.activity;
        let proc = self.cleanup.proc;
        state::declare(config, state::Activity::Inventory);
        let previous = state::snapshot(config, Access::Locked);
        let quick = scan::Observation::Quick(previous.as_ref());
        let snapshot =
            scan::scan_with_activity(config, policy, self.cancel, activity, proc, quick)?;
        ensure!(!self.cancel.load(Ordering::Relaxed), "Stopped");
        state::save_snapshot(config, &snapshot)?;
        Ok(snapshot)
    }
    // The cleanup is already recorded; a failed follow-up inventory leaves
    // the previous one for the next run.
    fn refresh(&self, policy: &Policy) {
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Err(error) = self.inventory(policy) {
            eprintln!("storage-daemon: inventory after cleanup failed: {error:#}");
        }
    }
    // Best effort: on a full disk this may fail, and the next run repeats
    // the work it would have skipped.
    fn save(&self, tending: Tending) {
        let path = state::file(self.cleanup.config, TENDING);
        if let Err(error) = state::save(&path, &tending) {
            eprintln!("storage-daemon: {TENDING} not saved: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cleanup, TENDING, Tend, Tending};
    use crate::clean::Owners;
    use crate::{
        model::{Config, DAY, GIB, NOTHING_LEFT, Policy, Run, now},
        state,
    };
    use std::{
        cell::Cell,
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
        state::save_policy(config, &armed).unwrap();
    }
    fn idle(_: &str) -> bool {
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
        let cleanup = Cleanup {
            config,
            owners: Owners::All,
            activity: &idle,
            expired,
            available,
            proc: Path::new("/proc"),
        };
        let cancel = AtomicBool::new(false);
        let tend = Tend {
            cleanup,
            at,
            cancel: &cancel,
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
        state::load(&state::file(config, TENDING))
            .unwrap()
            .unwrap_or_default()
    }
    fn history(config: &Config) -> Vec<Run> {
        state::history(config, state::Access::Shared)
    }
    fn present(modules: &Path) -> bool {
        modules.join("pkg/index.js").exists()
    }

    #[test]
    fn tend_exits_without_the_lock_unless_due_and_yields_to_running_work() {
        let (_temp, config, modules) = fixture(1);
        let at = now() + 3 * DAY;
        let lock = state::directory(&config).join("operation.lock");
        // Off: nothing saved, a configured opt-in, or a corrupt saved policy.
        assert!(tend_at(&config, at, &low).is_none());
        let mut configured = config.clone();
        configured.policy.auto_enabled = true;
        assert!(tend_at(&configured, at, &low).is_none());
        fs::create_dir_all(state::directory(&config)).unwrap();
        fs::write(state::file(&config, "policy.json"), "{").unwrap();
        assert!(tend_at(&config, at, &low).is_none());
        // On, with space above the floor and housekeeping done an hour ago.
        arm(&config);
        let recent = Tending {
            housekept_at: at - 3600,
            backoff_until: 0,
        };
        state::save(&state::file(&config, TENDING), &recent).unwrap();
        assert!(tend_at(&config, at, &plenty).is_none());
        // None of these took the lock or touched anything.
        assert!(!lock.exists());
        // Space is low, but another operation holds the lock: yield.
        let held = state::lock(&config).unwrap();
        assert!(tend_at(&config, at, &low).is_none());
        drop(held);
        assert!(present(&modules[0]));
        assert!(history(&config).is_empty());
        assert_eq!(tending(&config), recent);
    }

    #[test]
    fn pressure_cleans_until_the_target_and_waits_an_hour_when_little_was_left() {
        let (_temp, config, modules) = fixture(3);
        arm(&config);
        // Inside retention: only free space selects these caches.
        let at = now() + 3 * DAY;
        let recent = Tending {
            housekept_at: at,
            backoff_until: 0,
        };
        state::save(&state::file(&config, TENDING), &recent).unwrap();
        // Freeing a cache stands in for 60 GiB: the target of 150 GiB is
        // reached once two of the three are gone.
        let freed = || modules.iter().filter(|m| !present(m)).count() as u64;
        let available = |_: &Path| Ok(30 * GIB + 60 * GIB * freed());
        let run = tend_at(&config, at, &available).unwrap();
        assert_eq!(run.trigger, "pressure");
        assert_eq!(freed(), 2, "{run:?}");
        assert_eq!((run.removed, run.skipped), (2, 0));
        // Reclaimed under 1 GiB in fact: it says so and waits.
        assert_eq!(run.details, [NOTHING_LEFT]);
        assert_eq!(tending(&config).backoff_until, at + 3600);
        assert_eq!(history(&config).len(), 1);
        // Still low ten minutes later, but waiting: nothing runs.
        assert!(tend_at(&config, at + 600, &low).is_none());
        // After the hour it runs again and removes the last cache.
        let run = tend_at(&config, at + 3601, &low).unwrap();
        assert_eq!(run.removed, 1, "{run:?}");
        assert!(modules.iter().all(|m| !present(m)));
        // Nothing left: these rows keep one, with the latest time.
        for hour in [3, 5] {
            let run = tend_at(&config, at + hour * 3600, &low).unwrap();
            assert_eq!(run.removed, 0);
            assert_eq!(run.details, [NOTHING_LEFT]);
        }
        let recorded = history(&config);
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[0].started_at, at + 5 * 3600);
        assert!(recorded.iter().all(|r| r.trigger == "pressure"));
    }

    #[test]
    fn housekeeping_runs_every_twelve_hours_and_idle_rows_collapse_per_trigger() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        // Past retention: age alone selects it.
        let at = now() + 31 * DAY;
        let before = crate::scan::scan(&config, &config.policy, &AtomicBool::new(false));
        let before = before.unwrap().candidates[0].bytes;
        // The removal's time check sees what the run announces meanwhile.
        let announced = Cell::new(None);
        let expired = |deadline| {
            announced.set(state::activity(&config));
            past(deadline)
        };
        let run = tend_with(&config, at, &plenty, &expired).unwrap();
        assert_eq!((run.trigger.as_str(), run.removed), ("housekeeping", 1));
        assert_eq!(announced.get(), Some(state::Activity::Cleanup));
        assert_eq!(state::activity(&config), None);
        assert!(!present(&modules[0]));
        assert_eq!(tending(&config).housekept_at, at);
        // Measured again after removing: the saved inventory is the emptied cache.
        let saved = state::snapshot(&config, state::Access::Shared).unwrap();
        assert!(saved.candidates[0].bytes < before, "{saved:?}");
        assert!(tend_at(&config, at + 11 * 3600, &plenty).is_none());
        let hour = |h: u64| at + h * 3600;
        for h in [13, 26] {
            let run = tend_at(&config, hour(h), &plenty).unwrap();
            assert_eq!((run.trigger.as_str(), run.removed), ("housekeeping", 0));
        }
        assert_eq!(history(&config).len(), 2);
        // An idle pressure row does not replace housekeeping's, and the next
        // idle housekeeping row replaces its own among the newest idle rows.
        assert_eq!(
            tend_at(&config, hour(27), &low).unwrap().trigger,
            "pressure"
        );
        assert_eq!(history(&config).len(), 3);
        assert!(tend_at(&config, hour(39), &plenty).is_some());
        let triggers: Vec<_> = history(&config).into_iter().map(|r| r.trigger).collect();
        assert_eq!(triggers, ["housekeeping", "pressure", "housekeeping"]);
        assert_eq!(history(&config)[0].started_at, hour(39));
    }

    #[test]
    fn a_pressure_run_spends_at_most_ten_minutes_and_one_that_runs_out_also_waits() {
        let (_temp, config, modules) = fixture(1);
        arm(&config);
        let at = now() + 3 * DAY;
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
        assert_eq!(tending(&config).backoff_until, at + 3600);
        // A run that ran out of time is shown as such, never collapsed.
        assert!(tend_at(&config, at + 3601, &low).is_some());
        assert_eq!(history(&config).len(), 2);
    }
}
