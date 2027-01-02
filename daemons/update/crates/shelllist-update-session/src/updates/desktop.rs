//! Tells the person how runs ended, each of them once. When that fails it never changes what
//! a run did, and it is tried again.
use super::catalog::{Catalog, Entry};
use crate::notification::{
    Incoming, NotificationAction, NotificationHints, NotificationService, UpdateNotice,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use shelllist_update_status::{Lane, NotificationOwner, Outcome, pending::PendingSet};
use shelllist_update_store::Store;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use update_api::building::{BackgroundBuild, BuildState};

const STOPPED: &str = "The battery is low, so the build was stopped. Nothing was installed.";

/// What was told. It is a record in the database of this daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Delivery {
    initialized: bool,
    #[serde(default)]
    manual_initialized: bool,
    seen: BTreeSet<String>,
    incidents: BTreeMap<String, String>,
    /// The pending set last announced; a changed set is announced once.
    #[serde(default)]
    pending: Option<String>,
    /// The build by itself that was stopped last, and told.
    #[serde(default)]
    stopped: Option<String>,
}

pub(super) struct Publisher {
    service: NotificationService,
    database: PathBuf,
    first_scan: bool,
}

impl Publisher {
    pub(super) fn new(service: NotificationService, database: PathBuf) -> Self {
        Self {
            service,
            database,
            first_scan: true,
        }
    }

    pub(super) async fn reconcile(&mut self, catalog: &Catalog) -> Result<()> {
        // What is not here now would be told once more after the restart.
        if !catalog.available || !catalog.errors.is_empty() || catalog.awaits_restart {
            return Ok(());
        }
        let old = self.load().await?;
        let mut state = old.clone();
        let events = state.events(catalog);
        if let Some(last) = events.last() {
            self.send(last, events.len(), state.incidents.len()).await?;
        }
        self.save(state, &old).await?;
        self.first_scan = false;
        Ok(())
    }

    async fn load(&self) -> Result<Delivery> {
        let database = self.database.clone();
        tokio::task::spawn_blocking(move || {
            let rows = Store::read_namespace(&database, "delivery", false)?.unwrap_or_default();
            let told = rows.first().map(|(_, told)| serde_json::from_str(told));
            Ok(told.transpose()?.unwrap_or_default())
        })
        .await?
    }

    async fn save(&self, state: Delivery, old: &Delivery) -> Result<()> {
        if state == *old {
            return Ok(());
        }
        let database = self.database.clone();
        tokio::task::spawn_blocking(move || {
            let row = ("session".into(), serde_json::to_string(&state)?);
            Store::open(&database, true, false)?.replace("delivery", &[row])
        })
        .await
        .context("Join update delivery persistence")?
    }

    /// One notification when the pending set changes; none while it is
    /// unchanged, after a restart, or while nothing is pending.
    pub(super) async fn announce(&mut self, set: &PendingSet) -> Result<()> {
        let old = self.load().await?;
        let id = (!set.items.is_empty()).then(|| set.id.clone());
        if id.is_some() && id != old.pending {
            let (summary, body) = super::pending::announcement(set);
            let notification = notification(summary, body, "Open Updates");
            let key = format!("updates:pending:{}", set.id);
            let notice = UpdateNotice {
                key,
                run_id: None,
                notification,
            };
            self.service.notify_once(notice).await?;
        }
        let state = Delivery {
            pending: id,
            ..old.clone()
        };
        self.save(state, &old).await
    }

    /// One warning for each time that a low battery stops the build that the computer began
    /// by itself. It is in no history.
    pub(super) async fn warn(&mut self, build: Option<&BackgroundBuild>) -> Result<()> {
        let stopped = build.filter(|it| it.state == BuildState::BatteryLow);
        let stopped = stopped.map(|it| format!("{}:{}", it.plan, it.since));
        let old = self.load().await?;
        if let Some(id) = &stopped
            && old.stopped != stopped
        {
            let summary = "Build stopped: the battery is low".to_owned();
            let body = format!("{STOPPED} It goes on with mains power.");
            let notification = notification(summary, body, "Open Updates");
            let key = format!("updates:stopped:{id}");
            let notice = UpdateNotice {
                key,
                run_id: None,
                notification,
            };
            self.service.notify_once(notice).await?;
        }
        let state = Delivery {
            stopped,
            ..old.clone()
        };
        self.save(state, &old).await
    }

    async fn send(&self, last: &Entry, count: usize, unresolved: usize) -> Result<()> {
        let catchup = self.first_scan || count > 1;
        let (summary, body) = if catchup {
            (
                "Recent updates to review".to_owned(),
                format!(
                    "{count} update outcome(s); {unresolved} unresolved issue(s). Open Updates to review."
                ),
            )
        } else {
            (last.run.title.clone(), outcome_body(last))
        };
        let notification = notification(summary, body, "Review update");
        let id = &last.job().id;
        let notice = UpdateNotice {
            // Stable across a crash after delivery but before the cursor write.
            key: format!("updates:run:{id}"),
            run_id: (!catchup).then(|| id.clone()),
            notification,
        };
        self.service.notify_once(notice).await
    }
}

/// It stays until somebody has seen it, and a click on it opens the updates.
fn notification(summary: String, body: String, action: &str) -> Incoming {
    Incoming {
        app_name: "Shelllist Updates".into(),
        app_icon: "shelllist-updates".into(),
        summary,
        body,
        actions: vec![NotificationAction {
            key: "default".into(),
            label: action.into(),
        }],
        hints: NotificationHints {
            desktop_entry: "shelllist-updates".into(),
            urgency: 1,
            category: "system.update".into(),
            suppress_sound: true,
            ..Default::default()
        },
        expire_timeout: -1,
    }
}

impl Delivery {
    fn events<'a>(&mut self, catalog: &'a Catalog) -> Vec<&'a Entry> {
        let (worker_initial, manual_initial) = (!self.initialized, !self.manual_initialized);
        let initial = |entry: &Entry| {
            if entry.is_manual() {
                manual_initial
            } else {
                worker_initial
            }
        };
        let mut events = Vec::new();
        // Process chronologically; a later recovery can retire an earlier issue.
        for entry in catalog.entries.iter().rev().filter(|e| {
            e.run.outcome != Outcome::Running
                && e.run.record.notification_owner == NotificationOwner::Desktop
        }) {
            if self.seen.contains(&entry.job().id) {
                continue;
            }
            let new_problem = update_incidents(self, entry);
            let completed = match entry.run.outcome {
                Outcome::Activated | Outcome::Staged | Outcome::Partial => true,
                // Somebody waits for that build, and it does not begin again.
                Outcome::BatteryLow => true,
                Outcome::Current | Outcome::Completed => entry.is_manual(),
                _ => false,
            };
            if new_problem || (!initial(entry) && completed) {
                events.push(entry);
            }
            self.seen.insert(entry.job().id.clone());
        }
        self.initialized = true;
        self.manual_initialized = true;
        // Retention follows the producer's bounded catalog, not an unbounded outbox.
        let retained: BTreeSet<_> = catalog
            .entries
            .iter()
            .map(|e| e.job().id.as_str())
            .collect();
        self.seen.retain(|id| retained.contains(id.as_str()));
        events.retain(|entry| {
            !initial(entry)
                || incident_pairs(entry)
                    .iter()
                    .any(|(key, value)| self.incidents.get(key) == Some(value))
        });
        events
    }
}

fn outcome_body(entry: &Entry) -> String {
    let record = &entry.run.record;
    // No raw journal/error body in desktop popups.
    match entry.run.outcome {
        outcome if outcome.is_problem() => {
            "Review the recorded outcome and diagnostics in Updates.".into()
        }
        Outcome::BatteryLow => STOPPED.into(),
        Outcome::Staged => {
            "The candidate is staged for the next boot, not activated in this session.".into()
        }
        Outcome::Current if entry.is_manual() => {
            "The rebuild completed without changing the recorded system.".into()
        }
        Outcome::Completed if entry.is_manual() => {
            "Rebuild command completed. Review the recorded deployment status in Updates.".into()
        }
        _ if record.lane == Lane::System => {
            "System activation completed. Review the recorded run for details.".into()
        }
        _ => format!(
            "{} component(s) changed. Review the run for details.",
            record.components.iter().filter(|c| c.changed).count()
        ),
    }
}

/// What the job itself is called among the incidents.
fn job_incident(entry: &Entry) -> String {
    format!("{}:{}", entry.run.record.lane, entry.job().operation)
}

fn incident_pairs(entry: &Entry) -> Vec<(String, String)> {
    let job = entry.job();
    if entry.run.outcome == Outcome::Interrupted && job.exit_code == Some(130) {
        return Vec::new();
    }
    let components = &entry.run.record.components;
    let mut pairs: Vec<_> = components
        .iter()
        .filter(|c| c.phase != "held")
        .filter_map(|c| {
            c.incident
                .as_ref()
                .map(|incident| (format!("tool:{}", c.name), incident.clone()))
        })
        .collect();
    if pairs.is_empty()
        && !components.iter().any(|c| c.phase == "held")
        && entry.run.outcome.is_problem()
    {
        let why = job.error.as_deref().unwrap_or(entry.run.outcome.as_str());
        let why = why.lines().next().unwrap_or("unknown");
        pairs.push((job_incident(entry), why.chars().take(256).collect()));
    }
    pairs
}

fn update_incidents(state: &mut Delivery, entry: &Entry) -> bool {
    let pairs = incident_pairs(entry);
    let fresh = pairs
        .iter()
        .any(|(key, value)| state.incidents.get(key) != Some(value));
    for component in &entry.run.record.components {
        if component.phase == "held"
            || (component.incident.is_none()
                && ["current", "activated"].contains(&component.phase.as_str()))
        {
            state.incidents.remove(&format!("tool:{}", component.name));
        }
    }
    if pairs.is_empty()
        && matches!(
            entry.run.outcome,
            Outcome::Current
                | Outcome::Activated
                | Outcome::Staged
                | Outcome::Ready
                | Outcome::Approved
        )
    {
        state.incidents.remove(&job_incident(entry));
    }
    state.incidents.extend(pairs);
    fresh
}

#[cfg(test)]
mod tests {
    use super::{
        super::{HistoryMonitor, catalog::test_entry, history, manual, manual_tests},
        *,
    };
    use crate::{Config, notification::tests::Shown, state::StateStore};
    use shelllist_update_store::public::Ledger;
    use std::path::Path;

    fn publisher(shown: &Shown, root: &Path) -> Publisher {
        Publisher::new(shown.service(), root.join("delivery.db"))
    }
    fn monitor(root: &Path) -> HistoryMonitor {
        HistoryMonitor {
            publisher: Some(publisher(&Shown::default(), root)),
            ..HistoryMonitor::default()
        }
    }
    fn config(root: &Path) -> Config {
        Config {
            state_dir: root.join("absent-worker"),
            rebuild_dir: Some(root.into()),
            ..crate::tests::config(root)
        }
    }
    fn store_told(root: &Path, rows: &[(String, String)]) {
        let store = Store::open(&root.join("delivery.db"), true, false).unwrap();
        store.replace("delivery", rows).unwrap();
    }

    #[tokio::test]
    #[ignore = "manual resource audit; run alone with --ignored --nocapture"]
    async fn profile_update_idle_history() {
        let root = tempfile::tempdir().unwrap();
        let rows = (0..1000).map(|i| manual_tests::report(root.path(), i, 0, true));
        manual_tests::publish(root.path(), &rows.collect::<Vec<_>>());
        manual::import_history(root.path()).unwrap();
        let (mut monitor, config) = (monitor(root.path()), config(root.path()));
        let store = StateStore::default();
        monitor.refresh(&store, &config).await.unwrap();
        let start = std::time::Instant::now();
        for _ in 0..25 {
            monitor.refresh(&store, &config).await.unwrap();
        }
        println!(
            "25 unchanged 1000-run refreshes: {:.3} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }

    async fn reconcile_manual(publisher: &mut Publisher, root: &Path) {
        let catalog = history::load_catalog(&Ledger::of(&root.join("absent-worker")), Some(root));
        publisher.reconcile(&catalog).await.unwrap();
    }

    #[tokio::test]
    async fn delivery_failure_does_not_hide_invalidation_and_unchanged_catalogs_retry() {
        let root = tempfile::tempdir().unwrap();
        let (mut monitor, config) = (monitor(root.path()), config(root.path()));
        let store = StateStore::default();
        store.publish(Default::default());
        let mut states = store.subscribe();
        store_told(root.path(), &[("session".into(), "broken".into())]);
        for changed in [true, false] {
            assert!(monitor.refresh(&store, &config).await.is_err());
            assert_eq!(states.has_changed().unwrap(), changed);
            states.mark_unchanged();
        }
        store_told(root.path(), &[]);
        monitor.refresh(&store, &config).await.unwrap();
        assert!(!states.has_changed().unwrap());
        // A successful revision does not reopen delivery storage on every poll.
        store_told(root.path(), &[("session".into(), "broken".into())]);
        monitor.refresh(&store, &config).await.unwrap();
        manual_tests::publish(
            root.path(),
            &[manual_tests::report(root.path(), 1, 0, true)],
        );
        assert!(monitor.refresh(&store, &config).await.is_err());
        assert!(
            states.has_changed().unwrap(),
            "changed history still invalidates before a delivery error"
        );
    }

    #[tokio::test]
    async fn manual_rebuilds_notify_after_import_and_do_not_replay_after_restart() {
        use super::super::manual_tests::{publish, report};
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let shown = Shown::default();
        let mut told = publisher(&shown, root);
        // Someone who was told of the worker's runs only: that must not turn an old manual
        // ledger into a new notification backlog.
        let worker_only = Delivery {
            initialized: true,
            ..Delivery::default()
        };
        told.save(worker_only, &Delivery::default()).await.unwrap();
        let mut reports = vec![report(root, 0, 1, false), report(root, 1, 0, true)];
        publish(root, &reports);
        reconcile_manual(&mut told, root).await;
        assert!(
            shown.all().is_empty(),
            "old successful rebuilds import silently"
        );
        for (index, code, changed, summary) in [
            (2, 1, false, "Manual rebuild failed"),
            (3, 0, true, "System rebuilt successfully"),
            (4, 0, false, "system unchanged"),
        ] {
            reports.push(report(root, index, code, changed));
            publish(root, &reports);
            reconcile_manual(&mut told, root).await;
            let active = shown.all();
            assert_eq!(active.len(), index as usize - 1);
            assert!(active.iter().any(|n| n.summary.contains(summary)));
            // Every outcome remains idempotent across a restart of this daemon.
            told = publisher(&shown, root);
            reconcile_manual(&mut told, root).await;
            assert_eq!(shown.all().len(), active.len());
        }
    }

    #[tokio::test]
    async fn a_build_by_itself_that_a_low_battery_stops_is_told_once_each_time() {
        let directory = tempfile::tempdir().unwrap();
        let shown = Shown::default();
        let build = |state, since| BackgroundBuild {
            state,
            since,
            ..update_api::examples::background_build()
        };
        let stopped = |since| build(BuildState::BatteryLow, since);
        let begun = build(BuildState::Begun, 2);
        for (build, told) in [
            (None, 0),
            (Some(stopped(1)), 1),
            (Some(stopped(1)), 1),
            (Some(begun), 1),
            (Some(stopped(3)), 2),
        ] {
            // Each time another one, as after a start.
            let mut publisher = publisher(&shown, directory.path());
            publisher.warn(build.as_ref()).await.unwrap();
            assert_eq!(shown.all().len(), told);
        }
        assert!(shown.all()[0].body.contains("Nothing was installed"));
    }

    /// Between an installation and the restart the runs are not there. They are not new ones
    /// when they come back, and a battery that was low is told.
    #[tokio::test]
    async fn what_is_back_after_the_restart_is_not_told_again() {
        let directory = tempfile::tempdir().unwrap();
        let shown = Shown::default();
        let run = || {
            let mut stopped = entry("system", None);
            stopped.run.outcome = Outcome::BatteryLow;
            stopped.run.record.notification_owner = NotificationOwner::Desktop;
            stopped
        };
        let whole = |entries| Catalog {
            available: true,
            entries,
            ..Catalog::default()
        };
        let mut told = publisher(&shown, directory.path());
        told.reconcile(&whole(vec![])).await.unwrap();
        told.reconcile(&whole(vec![run()])).await.unwrap();
        let first = shown.all();
        assert_eq!(first.len(), 1);
        assert!(first[0].body.contains("The battery is low"), "{first:?}");
        let installed = Catalog {
            awaits_restart: true,
            ..whole(vec![])
        };
        told.reconcile(&installed).await.unwrap();
        told = publisher(&shown, directory.path());
        told.reconcile(&whole(vec![run()])).await.unwrap();
        assert_eq!(shown.all().len(), 1);
    }

    #[tokio::test]
    async fn a_pending_set_is_announced_once_including_across_restarts() {
        use super::super::pending::tests::set;
        let directory = tempfile::tempdir().unwrap();
        let shown = Shown::default();
        let publisher = || publisher(&shown, directory.path());
        let six = set(&[("sops-nix", 128), ("NixOS", 112)]);
        let mut first = publisher();
        for _ in 0..2 {
            first.announce(&six).await.unwrap();
        }
        let active = shown.all();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].summary, "2 updates pending");
        assert!(active[0].body.contains("sops-nix, 128 days"));
        assert_eq!(active[0].actions[0].key, "default");
        // A restarted session remembers the set it already announced.
        publisher().announce(&six).await.unwrap();
        assert_eq!(shown.all().len(), 1);
        // Nothing pending is silent; a set that returns or changes is new.
        publisher().announce(&set(&[])).await.unwrap();
        assert_eq!(shown.all().len(), 1);
        publisher().announce(&set(&[("NixOS", 113)])).await.unwrap();
        assert_eq!(shown.all().len(), 2);
    }

    fn entry(name: &str, incident: Option<&str>) -> Entry {
        test_entry("run-1", 1, name, incident)
    }
    #[test]
    fn failures_are_per_incident_and_unrelated_success_does_not_clear_them() {
        let mut state = Delivery::default();
        let failed = entry("pi", Some("pi:build:a"));
        assert!(update_incidents(&mut state, &failed));
        assert!(!update_incidents(&mut state, &failed));
        assert!(!update_incidents(&mut state, &entry("codex", None)));
        assert_eq!(state.incidents.len(), 1);
        assert!(update_incidents(
            &mut state,
            &entry("codex", Some("codex:build:b"))
        ));
        assert!(!update_incidents(&mut state, &entry("pi", None)));
        assert_eq!(state.incidents.len(), 1);
        assert!(
            update_incidents(&mut state, &failed),
            "recurrence after recovery is new"
        );
    }
    #[test]
    fn deliberate_hold_and_control_c_are_not_failure_popups() {
        let mut held = entry("pi", Some("pi:hold:1"));
        held.run.record.components[0].phase = "held".into();
        assert!(!update_incidents(&mut Delivery::default(), &held));
        held.run.outcome = Outcome::Interrupted;
        held.run.record.job.exit_code = Some(130);
        assert!(incident_pairs(&held).is_empty());
    }
}
