//! What the daemon does while its database is late, damaged, gone or somebody else's,
//! what it asks the person, and what each answer does.
use super::{ApplicationService, Arc, QueryParams, UpdateSettingsParams, now_milliseconds};
use crate::{
    api::ApiService,
    catalog::Catalog,
    model::ResourceUsage,
    persistence::{
        Storage,
        testing::{Fault, Faults, LONG, config},
    },
    software::Cache,
};
use serde_json::{Value, json};
use shelllist_daemon_core::persistence::{Choice, Choose, Persistence, Problem, State};
use std::{future::Future, path::Path, time::Duration};
use store::{Waiting, Why};
use tempfile::TempDir;

const EDITOR: &str = "editor.desktop";

/// A service with one application, its database and the task that looks after it, but
/// without the trackers of the live desktop.
struct Daemon {
    service: Arc<ApplicationService>,
    api: ApiService,
    faults: Faults,
    directory: Arc<TempDir>,
    _applications: TempDir,
}

impl Daemon {
    async fn start() -> Self {
        let daemon = Self::start_on(Arc::new(tempfile::tempdir().unwrap()), Faults::default());
        let daemon = daemon.await;
        daemon.until(State::Ready).await;
        daemon
    }

    async fn start_on(directory: Arc<TempDir>, faults: Faults) -> Self {
        let applications = tempfile::tempdir().unwrap();
        std::fs::write(
            applications.path().join(EDITOR),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\nCategories=Development;\n",
        )
        .unwrap();
        let storage = Storage::start(Some(config(directory.path()).with_faults(&faults)));
        let catalog = Catalog::from_paths(vec![applications.path().into()]);
        let software = Cache::new("/nonexistent/worker".into());
        let service =
            ApplicationService::build_with_catalog(None, storage, Some(software), catalog);
        let caretaker = tokio::spawn(super::until_shutdown(
            super::persistence::track(Arc::downgrade(&service)),
            service.stop.subscribe(),
        ));
        service.background_tasks.lock().unwrap().push(caretaker);
        Self {
            api: ApiService::new(Arc::clone(&service)),
            service,
            faults,
            directory,
            _applications: applications,
        }
    }

    async fn stop(self) -> Arc<TempDir> {
        self.service.shutdown().await;
        self.directory
    }

    async fn call(&self, method: &str, params: Value) -> Value {
        self.api.dispatch_owned(method, params, None).await
    }

    /// The category that the launcher shows for the only application.
    async fn category(&self) -> String {
        let query = json!({"query": "", "limit": 10});
        let query: QueryParams = serde_json::from_value(query).unwrap();
        let page = self.service.query(query).await.unwrap();
        assert_eq!(page.applications.len(), 1);
        page.applications[0].identity.category.clone()
    }

    async fn set_category(&self, category: &str) -> anyhow::Result<()> {
        let params = UpdateSettingsParams {
            target_id: EDITOR.into(),
            category: Some(Some(category.into())),
            new_workspace: None,
            autostart: None,
        };
        self.service.update_settings(params).await.map(drop)
    }

    async fn catalog_error(&self) -> Option<String> {
        let catalog = self.service.software_catalog(false).await.unwrap();
        assert_eq!(catalog.entries.len(), 1);
        catalog.error
    }

    async fn record(&self) {
        let now = now_milliseconds() / 15_000 * 15_000;
        let mut history = self.service.history.lock().await;
        let usage = ResourceUsage::default();
        let samples = [(EDITOR, &usage)];
        history.record_batch(now, 1.0, samples).await.unwrap();
    }

    /// How many points the history has, or its error.
    async fn points(&self) -> Result<usize, String> {
        let params = json!({"target_id": EDITOR});
        let reply = self.call("applications.history", params).await;
        if reply["ok"] == true {
            let points = &reply["data"]["history"]["points"];
            return Ok(points.as_array().unwrap().len());
        }
        assert_eq!(reply["error"]["code"], "daemon-unavailable");
        Err(reply["error"]["message"].as_str().unwrap().into())
    }

    /// The live part of the daemon works, and everything about the past says why it does
    /// not.
    async fn runs_without_its_database(&self) {
        assert_eq!(self.category().await, "code", "the default of its entry");
        let error = self.catalog_error().await.unwrap();
        assert!(
            error.starts_with("software catalog store unavailable: "),
            "{error}"
        );
        let refused = self.set_category("text").await.unwrap_err().to_string();
        assert!(
            refused.starts_with("software catalog store unavailable: ")
                && refused.ends_with("; preferences cannot be saved"),
            "{refused}"
        );
        self.record().await;
        let error = self.points().await.unwrap_err();
        assert!(
            error.starts_with("resource history unavailable: "),
            "{error}"
        );
        let params = json!({"since_ms": 0});
        let energy = self.call("applications.energyOverview", params).await;
        assert_eq!(energy["error"]["code"], "daemon-unavailable");
    }

    async fn until(&self, state: State) -> Persistence {
        let mut changes = self.service.subscribe_persistence();
        let wait = changes.wait_for(|now| now.state == state);
        within(wait).await.unwrap().clone()
    }

    /// The first moments are `without` too, when nobody has tried yet.
    async fn until_opening_failed(&self) -> Persistence {
        let mut changes = self.service.subscribe_persistence();
        let failed = |now: &Persistence| now.detail != "the database is being opened";
        let now = within(changes.wait_for(failed)).await.unwrap().clone();
        assert_eq!(now.state, State::Without);
        now
    }

    async fn until_category(&self, category: &str) {
        within(async {
            while self.category().await != category {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
    }

    async fn choose(&self, question: i64, choice: Choice) -> Value {
        let params = serde_json::to_value(Choose { question, choice }).unwrap();
        within(self.call("applications.persistence.choose", params)).await
    }
}

async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(LONG, work).await.expect("in time")
}

fn database(directory: &Path) -> std::path::PathBuf {
    directory.join("she3list.app.db")
}

/// A directory in which the daemon ran once: the person moved the editor to "media", a
/// snapshot was taken, and then the person changed their mind to "browser".
async fn used(snapshot: bool) -> Arc<TempDir> {
    let daemon = Daemon::start().await;
    daemon.set_category("media").await.unwrap();
    daemon.record().await;
    daemon.service.save_history().await;
    if snapshot {
        daemon.service.storage.snapshot().await;
    }
    daemon.set_category("browser").await.unwrap();
    daemon.stop().await
}

/// The daemon answers before its database is open. What needs it waits for it.
#[tokio::test]
async fn a_change_in_the_first_moments_waits_for_the_database() {
    let directory = Arc::new(tempfile::tempdir().unwrap());
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    assert_eq!(daemon.service.persistence().state, State::Without);
    daemon.set_category("media").await.unwrap();
    let directory = daemon.stop().await;
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    assert_eq!(daemon.points().await, Ok(0));
    daemon.until_category("media").await;
    daemon.stop().await;
}

#[tokio::test]
async fn preferences_that_arrive_after_the_first_query_reach_whoever_listens() {
    let directory = used(false).await;
    let faults = Faults::default();
    faults.always(Fault::Open);
    let daemon = Daemon::start_on(directory, faults).await;
    let mut states = daemon.service.subscribe_state();
    let without = daemon.until_opening_failed().await;
    assert!(without.retrying && without.question.is_none());
    daemon.runs_without_its_database().await;
    let before = daemon.service.revisions().await;
    daemon.faults.clear();
    let ready = daemon.until(State::Ready).await;
    assert_eq!(ready, Persistence::ready(None));
    // The event that makes the shell ask again.
    within(async { while states.recv().await.unwrap().settings == before.settings {} }).await;
    assert_eq!(daemon.category().await, "browser");
    assert_eq!(daemon.catalog_error().await, None);
    daemon.record().await;
    assert!(daemon.points().await.unwrap() >= 1);
    daemon.set_category("text").await.unwrap();
    assert_eq!(daemon.category().await, "text");
    daemon.stop().await;
}

/// The catalog that was put together without the database is stored when it is there.
#[tokio::test]
async fn a_store_that_comes_back_while_the_daemon_runs_gets_the_catalog() {
    let faults = Faults::default();
    faults.always(Fault::Open);
    let daemon = Daemon::start_on(Arc::new(tempfile::tempdir().unwrap()), faults).await;
    daemon.until_opening_failed().await;
    daemon.runs_without_its_database().await;
    daemon.faults.clear();
    daemon.until(State::Ready).await;
    let catalog = daemon.service.software_catalog(false).await.unwrap();
    let stored = within(async {
        loop {
            let loaded = crate::software::store::load(&daemon.service.storage).await;
            if let Some(stored) = loaded.unwrap().stored {
                return stored;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(
        (stored.revision, stored.observed_at),
        (catalog.revision, catalog.observed_at)
    );
    let directory = daemon.stop().await;
    // An unchanged catalog keeps the time at which it was first seen.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let again = Daemon::start_on(directory, Faults::default()).await;
    again.until(State::Ready).await;
    within(async {
        while again.service.storage.generation() != *again.service.settings_updates.lock().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let later = again.service.software_catalog(false).await.unwrap();
    if later.revision == catalog.revision {
        assert_eq!(later.observed_at, catalog.observed_at);
    }
    again.stop().await;
}

/// Whoever stores the catalog goes away at some moment, and at once the catalog is again
/// what it was before. The write that is still on its way must not be the last word.
#[tokio::test]
async fn a_catalog_that_was_cut_off_does_not_mix_with_the_next() {
    let daemon = Daemon::start().await;
    let service = &daemon.service;
    let observed = |name: &str| {
        let editor =
            json!({"scope": "system", "name": "editor", "version": name, "desktop_ids": [EDITOR]});
        let observations = json!({
            "schema_version": 1,
            "applications": {"available": true, "total": 1, "packages": [editor]},
            "tools": [{"tool": name, "text": "x".repeat(300_000)}],
        });
        Arc::new(serde_json::from_value(observations).unwrap())
    };
    for polls in 0..12 {
        for name in [format!("first {polls}"), "as before".into()] {
            let catalog = Arc::clone(&*service.catalog.read().await);
            let settings = Arc::clone(&*service.settings.read().await);
            let mut held = service.software.lock().await;
            let cache = held.as_mut().unwrap();
            cache.observations = observed(&name);
            cache.current(&catalog, &settings);
            drop(held);
            let mut storing = std::pin::pin!(service.store_catalog());
            if name.starts_with("first") {
                for _ in 0..polls {
                    if futures::poll!(storing.as_mut()).is_ready() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            } else {
                within(storing).await.unwrap();
                // Behind everything that was on its way.
                let last = store::sql!("DELETE FROM app__preferences");
                service.storage.write(vec![last]).await.unwrap();
                let loaded = crate::software::store::load(&service.storage)
                    .await
                    .unwrap();
                assert_eq!(loaded.observations.unwrap().tools[0]["tool"], name);
            }
        }
    }
    daemon.stop().await;
}

/// How the database is broken before the daemon starts.
fn break_file(directory: &Path, problem: Problem) {
    let file = database(directory);
    match problem {
        Problem::Missing => std::fs::remove_file(&file).unwrap(),
        _ => std::fs::write(&file, "not a database".repeat(1000)).unwrap(),
    }
    let _ = std::fs::remove_file(directory.join("she3list.app.db-wal"));
}

async fn asks_at_start(problem: Problem) {
    let directory = used(true).await;
    break_file(directory.path(), problem);
    let before = std::fs::read(database(directory.path())).ok();
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let broken = daemon.until(State::Broken).await;
    let question = broken.question.unwrap();
    assert_eq!(question.problem, problem);
    assert!(question.snapshot_ms.is_some() && !question.deletes);
    assert_eq!(
        question.choices,
        [
            Choice::RestoreSnapshot,
            Choice::StartEmpty,
            Choice::TryAgain
        ]
    );
    assert!(!question.detail.is_empty() && !broken.detail.is_empty());
    daemon.runs_without_its_database().await;
    // The same question over the socket, and nothing has happened to the file.
    let reply = daemon.call("applications.persistence", json!({})).await;
    assert_eq!(reply["data"]["persistence"]["question"]["id"], question.id);
    let after = std::fs::read(database(daemon.directory.path())).ok();
    assert_eq!(before, after, "nobody chose anything");
    daemon.stop().await;
}

#[tokio::test]
async fn a_database_missing_at_start_is_asked_about() {
    asks_at_start(Problem::Missing).await;
}

#[tokio::test]
async fn a_database_damaged_at_start_is_asked_about() {
    asks_at_start(Problem::Damaged).await;
}

/// The first start of all has no database, and nobody is asked anything.
#[tokio::test]
async fn the_first_start_begins_empty_without_a_question() {
    let daemon = Daemon::start().await;
    assert_eq!(daemon.category().await, "code");
    assert_eq!(daemon.points().await, Ok(0));
    assert_eq!(daemon.service.persistence(), Persistence::ready(None));
    daemon.stop().await;
}

impl Daemon {
    /// Put garbage in the place of the database while the daemon uses it.
    async fn damage(&self) -> Persistence {
        let file = database(self.directory.path());
        let garbage = self.directory.path().join("garbage");
        std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
        let _ = std::fs::remove_file(self.directory.path().join("she3list.app.db-wal"));
        std::fs::rename(&garbage, &file).unwrap();
        self.until(State::Broken).await
    }
}

#[tokio::test]
async fn a_database_damaged_while_running_is_asked_about_and_restored_from_its_snapshot() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    daemon.until_category("browser").await;
    let question = daemon.damage().await.question.unwrap();
    // What the person chose is still in memory, and cannot be changed now.
    assert_eq!(daemon.category().await, "browser");
    assert!(daemon.set_category("text").await.is_err());
    assert!(daemon.points().await.is_err());
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let now = daemon.until(State::Ready).await;
    let recovery = now.last_recovery.unwrap();
    assert_eq!(recovery.restored_from_ms, question.snapshot_ms);
    assert!(!recovery.kept.is_empty());
    for kept in &recovery.kept {
        assert!(Path::new(kept).exists(), "{kept}");
    }
    // The database counts, also where memory knew something newer.
    daemon.until_category("media").await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.set_category("text").await.unwrap();
    let again = Daemon::start_on(daemon.stop().await, Faults::default()).await;
    again.until_category("text").await;
    again.stop().await;
}

#[tokio::test]
async fn starting_empty_forgets_everything_and_keeps_the_old_file() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    daemon.until_category("browser").await;
    let question = daemon.damage().await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let recovery = daemon.until(State::Ready).await.last_recovery.unwrap();
    assert_eq!(recovery.restored_from_ms, None);
    let kept = std::fs::read(&recovery.kept[0]).unwrap();
    assert!(kept.starts_with(b"not a database"));
    daemon.until_category("code").await;
    assert_eq!(daemon.points().await, Ok(0));
    daemon.stop().await;
}

#[tokio::test]
async fn trying_again_replaces_nothing_and_takes_a_database_that_was_put_back() {
    let directory = used(true).await;
    // The last writes may still be in the file beside the database.
    let beside = directory.path().join("she3list.app.db-wal");
    let sound = [database(directory.path()), beside]
        .map(|file| (std::fs::read(&file).unwrap_or_default(), file));
    break_file(directory.path(), Problem::Damaged);
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let question = daemon.until(State::Broken).await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::TryAgain).await;
    assert_eq!(reply["error"]["code"], "operation-failed", "{reply}");
    let still = daemon.until(State::Broken).await.question.unwrap();
    let file = std::fs::read(database(daemon.directory.path())).unwrap();
    assert!(file.starts_with(b"not a database"), "nothing was replaced");
    // The person puts a copy of their own back and says so.
    for (data, file) in sound {
        std::fs::write(file, data).unwrap();
    }
    let reply = daemon.choose(still.id, Choice::TryAgain).await;
    assert_eq!(reply["ok"], true, "{reply}");
    daemon.until(State::Ready).await;
    daemon.until_category("browser").await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}

#[tokio::test]
async fn without_a_snapshot_none_is_offered_and_asking_for_one_changes_nothing() {
    let directory = used(false).await;
    break_file(directory.path(), Problem::Damaged);
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let question = daemon.until(State::Broken).await.question.unwrap();
    assert_eq!(question.snapshot_ms, None);
    assert_eq!(question.choices, [Choice::StartEmpty, Choice::TryAgain]);
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert_eq!(reply["error"]["code"], "validation-error", "{reply}");
    let question = daemon.until(State::Broken).await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply["ok"], true, "{reply}");
    daemon.until(State::Ready).await;
    daemon.set_category("text").await.unwrap();
    daemon.stop().await;
}

#[tokio::test]
async fn an_answer_that_comes_too_late_does_nothing() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    daemon.until_category("browser").await;
    // Nothing was asked.
    let reply = daemon.choose(1, Choice::StartEmpty).await;
    assert_eq!(reply["error"]["code"], "stale-state", "{reply}");
    let question = daemon.damage().await.question.unwrap();
    // Another question was asked.
    let reply = daemon.choose(question.id - 1, Choice::StartEmpty).await;
    assert_eq!(reply["error"]["code"], "stale-state", "{reply}");
    assert_eq!(daemon.service.persistence().state, State::Broken);
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert_eq!(reply["ok"], true, "{reply}");
    daemon.until(State::Ready).await;
    // The second of two dialogs is answered after the first one.
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply["error"]["code"], "stale-state", "{reply}");
    daemon.until_category("media").await;
    daemon.stop().await;
}

/// Both are in this process, so this is about the file only. That a second daemon ends
/// because the first one has the socket is in `tests/session/persistence.rs`.
#[tokio::test]
async fn a_second_service_is_told_who_owns_the_file_and_takes_it_over() {
    let first = Daemon::start_on(used(false).await, Faults::default()).await;
    first.until_category("browser").await;
    let second = Daemon::start_on(Arc::clone(&first.directory), Faults::default()).await;
    let told = within(async {
        let mut changes = second.service.subscribe_persistence();
        let owned = |now: &Persistence| now.detail.contains(&std::process::id().to_string());
        changes.wait_for(owned).await.unwrap().clone()
    })
    .await;
    assert_eq!((told.state, told.retrying), (State::Without, true));
    assert!(told.question.is_none(), "there is nothing to choose");
    second.runs_without_its_database().await;
    first.set_category("media").await.unwrap();
    // When the first one ends, the second takes over what it left.
    first.stop().await;
    second.until(State::Ready).await;
    second.until_category("media").await;
    second.stop().await;
}

/// Nobody knows whether the change was stored. The answer says so, and what the database
/// says afterwards counts, also when memory never heard of it.
#[tokio::test]
async fn an_uncertain_preference_is_answered_as_such_and_read_again() {
    for (fault, expected) in [
        (Fault::CommitUnheard, "text"),
        (Fault::CommitLost, "browser"),
    ] {
        let daemon = Daemon::start().await;
        daemon.set_category("media").await.unwrap();
        daemon.service.settle_persistence().await;
        let behind = "UPDATE app__preferences SET payload=replace(payload,'media','browser')";
        let behind = vec![store::sql!(behind)];
        daemon.service.storage.write(behind).await.unwrap();
        assert_eq!(daemon.category().await, "media", "not known in memory");
        daemon.faults.once(fault);
        let change = json!({"target_id": EDITOR, "category": "text"});
        let reply = daemon.call("applications.settings.update", change).await;
        assert_eq!(reply["error"]["code"], "outcome-unknown", "{reply}");
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(!message.contains("cannot be saved"), "{message}");
        daemon.until_category(expected).await;
        daemon.set_category("code").await.unwrap();
        assert_eq!(daemon.category().await, "code");
        daemon.stop().await;
    }
}

#[tokio::test]
async fn without_a_state_directory_the_history_says_so() {
    let service = ApplicationService::build();
    let state = service.persistence();
    assert_eq!((state.state, state.retrying), (State::Without, false));
    let api = ApiService::new(Arc::clone(&service));
    for (method, params) in [
        ("applications.history", json!({"target_id": "app"})),
        ("applications.energyOverview", json!({"since_ms": 0})),
    ] {
        let reply = api.dispatch_owned(method, params, None).await;
        assert_eq!(reply["error"]["code"], "daemon-unavailable", "{reply}");
        let message = reply["error"]["message"].as_str().unwrap();
        assert_eq!(
            message,
            "resource history unavailable: there is no state directory to keep it in"
        );
    }
    let answer = json!({"question": 1, "choice": "start-empty"});
    let method = "applications.persistence.choose";
    let reply = api.dispatch_owned(method, answer, None).await;
    assert_eq!(reply["error"]["code"], "daemon-unavailable", "{reply}");
    service.shutdown().await;
}

/// The store takes up a sound file that it finds in the place of the other one, also
/// when nobody has answered its question.
#[tokio::test]
async fn a_database_that_comes_back_by_itself_is_read_again() {
    for asked in [false, true] {
        let directory = used(true).await;
        // The last writes may still be in the file beside the database.
        let log = directory.path().join("she3list.app.db-wal");
        let copy = [log, database(directory.path())]
            .map(|file| (std::fs::read(&file).unwrap_or_default(), file));
        let daemon = Daemon::start_on(directory, Faults::default()).await;
        daemon.until_category("browser").await;
        daemon.set_category("text").await.unwrap();
        daemon.service.settle_persistence().await;
        if asked {
            daemon.damage().await;
        }
        for (data, file) in copy {
            let other = daemon.directory.path().join("copy");
            std::fs::write(&other, data).unwrap();
            std::fs::rename(&other, file).unwrap();
        }
        daemon.until_category("browser").await;
        daemon.until(State::Ready).await;
        assert_eq!(daemon.service.persistence().last_recovery, None);
        daemon.stop().await;
    }
}

/// Two tell the shell about the database: the one who is late must not say what was true
/// before.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_messenger_tells_what_is_true_when_it_is_heard() {
    let directory = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    faults.always(Fault::Open);
    let config = config(directory.path()).with_faults(&faults);
    let service = ApplicationService::build_with(Storage::start(Some(config)));
    let changes = service.subscribe_persistence();
    let messenger = {
        // Whoever reads the state holds up whoever wants to change it.
        let reading = changes.borrow();
        let late = Arc::clone(&service);
        let messenger = tokio::spawn(async move { late.settle_persistence().await });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!messenger.is_finished());
        faults.clear();
        let began = std::time::Instant::now();
        while service.storage.ready().is_err() {
            assert!(began.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(reading);
        messenger
    };
    within(messenger).await.unwrap();
    assert_eq!(changes.borrow().state, State::Ready);
    service.shutdown().await;
}

/// The work goes on, but nobody can say yet that it was done.
#[tokio::test]
async fn an_answer_whose_work_outlasts_the_daemon_is_not_confirmed() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    let question = daemon.damage().await.question.unwrap();
    daemon.service.stop.send_replace(true);
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply["error"]["code"], "daemon-unavailable", "{reply}");
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(message.contains("is being carried out"), "{message}");
    within(async {
        while daemon.service.storage.ready().is_err() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(daemon.service.persistence().last_recovery.is_some());
    daemon.stop().await;
}

/// The store closes a file that it wants to check, and opens it again by itself. Whoever
/// asks in that moment waits for it.
#[tokio::test]
async fn a_question_during_a_check_of_the_file_waits_for_it() {
    let daemon = Daemon::start().await;
    daemon.record().await;
    let storage = &daemon.service.storage;
    let mut changes = storage.changes().unwrap();
    // As another program does that finds something wrong with it.
    let marker = daemon.directory.path().join("she3list.app.recover");
    std::fs::write(marker, "a test").unwrap();
    within(async {
        loop {
            changes.borrow_and_update();
            if let Err(error) = storage.ready() {
                break assert_eq!(error.why, Why::Waiting(Waiting::Recovery));
            }
            changes.changed().await.unwrap();
        }
    })
    .await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}
