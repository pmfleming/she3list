//! What the daemon does while its database is late, damaged, gone or somebody else's,
//! what it asks the person, and what each answer does.
use super::{ApplicationService, Arc, QueryParams, UpdateSettingsParams, now_milliseconds};
use crate::{
    catalog::Catalog,
    model::ResourceUsage,
    persistence::{
        Databases,
        testing::{Fault, Faults, Fixture, LONG, config},
    },
    rates::Rate,
    software::Cache,
};
use app_api::{
    kept::Kept,
    params::{EnergyOverviewParams, ResourceHistoryParams},
    refusals::NotChanged,
};
use shelllist_daemon_core::{
    persistence::{Choice, Choose, NotChosen, Part, Persistence, Problem, State},
    socket::{Refused, Unknown},
};
use shelllist_daemon_tokio::frames::refusal;
use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};
use store::{Waiting, Why};
use tempfile::TempDir;

mod question;

const EDITOR: &str = "editor.desktop";

/// A service with one application, its database and the task that looks after it, but
/// without the trackers of the live desktop.
struct Daemon {
    service: Arc<ApplicationService>,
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

    /// The faults are for both files.
    async fn start_on(directory: Arc<TempDir>, faults: Faults) -> Self {
        let history = faults.clone();
        Self::start_apart(directory, faults, &history).await
    }

    async fn start_apart(directory: Arc<TempDir>, faults: Faults, history: &Faults) -> Self {
        let applications = tempfile::tempdir().unwrap();
        std::fs::write(
            applications.path().join(EDITOR),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\nCategories=Development;\n",
        )
        .unwrap();
        let databases = Databases::failing(directory.path(), &faults, history);
        let catalog = Catalog::from_paths(vec![applications.path().into()]);
        let software = Cache::new(Some("/nonexistent".as_ref()));
        let service =
            ApplicationService::build_with_catalog(None, databases, Some(software), catalog);
        let caretaker = tokio::spawn(super::until_shutdown(
            super::persistence::track(Arc::downgrade(&service)),
            service.stop.subscribe(),
        ));
        let history = Arc::clone(&service.databases.history);
        let unasked = tokio::spawn(super::until_shutdown(
            history.answer_unasked(),
            service.stop.subscribe(),
        ));
        let mut tasks = service.background_tasks.lock().unwrap();
        tasks.extend([caretaker, unasked]);
        drop(tasks);
        Self {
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

    /// The category that the launcher shows for the only application.
    async fn category(&self) -> String {
        let page = self.service.query(QueryParams::default()).await.unwrap();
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
        self.record_ago(0).await;
    }

    /// A point of so many minutes ago.
    async fn record_ago(&self, minutes: u64) {
        let now = now_milliseconds() / 15_000 * 15_000 - minutes * 60_000;
        let mut history = self.service.history.lock().await;
        let usage = ResourceUsage::default();
        let samples = [(EDITOR, &usage)];
        history
            .record_batch(now, 1.0, Rate::Watched, samples)
            .await
            .unwrap();
    }

    /// How many points the history has, or its error.
    async fn points(&self) -> Result<usize, String> {
        let page = self
            .service
            .resource_history(ResourceHistoryParams::of(EDITOR));
        let page = page.await.map_err(unavailable)?;
        Ok(page.points.len())
    }

    /// The live part of the daemon works without the person's preferences, and says so.
    async fn runs_without_preferences(&self) {
        assert_eq!(self.category().await, "code", "the default of its entry");
        let error = self.catalog_error().await.unwrap();
        assert!(error.starts_with("preferences unavailable: "), "{error}");
        let refused = self.set_category("text").await.unwrap_err().to_string();
        assert!(
            refused.starts_with("preferences unavailable: ")
                && refused.ends_with("; preferences cannot be saved"),
            "{refused}"
        );
    }

    /// Everything about the past says why it is not there.
    async fn runs_without_a_history(&self) {
        self.record().await;
        let error = self.points().await.unwrap_err();
        assert!(
            error.starts_with("resource history unavailable: "),
            "{error}"
        );
        let all = EnergyOverviewParams {
            since_ms: 0,
            limit: 10,
        };
        unavailable(self.service.energy_overview(all).await.unwrap_err());
    }

    async fn until(&self, state: State) -> Persistence {
        let mut changes = self.service.subscribe_persistence();
        // Ready are both, and broken can only be the preferences.
        let both = |now: &Persistence| now.parts.iter().all(|part| part.state == State::Ready);
        let wanted = |now: &Persistence| now.state == state && (state != State::Ready || both(now));
        let now = within(changes.wait_for(of(wanted))).await.unwrap();
        now.databases.clone()
    }

    /// The first moments are `without` too, when nobody has tried yet.
    async fn until_opening_failed(&self) -> Persistence {
        let mut changes = self.service.subscribe_persistence();
        let failed = |now: &Persistence| now.detail != "the database is being opened";
        let now = within(changes.wait_for(of(failed)))
            .await
            .unwrap()
            .databases
            .clone();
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

    async fn choose(
        &self,
        question: i64,
        choice: Choice,
    ) -> Result<Persistence, Refused<NotChosen>> {
        let answer = self.service.choose_persistence(Choose { question, choice });
        within(answer).await.map(|now| now.databases)
    }
}

/// For a look at the databases alone.
fn of(look: impl Fn(&Persistence) -> bool) -> impl Fn(&Kept) -> bool {
    move |now| look(&now.databases)
}

/// The sentence of an error that says that there is no history now.
fn unavailable(error: anyhow::Error) -> String {
    let why = error.downcast::<crate::history::HistoryUnavailable>();
    why.expect("unavailable").to_string()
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
    if snapshot {
        daemon.service.databases.preferences.snapshot().await;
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
    daemon.runs_without_preferences().await;
    daemon.runs_without_a_history().await;
    let before = *states.borrow_and_update();
    daemon.faults.clear();
    let ready = daemon.until(State::Ready).await;
    assert_eq!(ready, Persistence::ready(None));
    // The event that makes the shell ask again.
    let heard = states.wait_for(|now| now.settings != before.settings);
    drop(within(heard).await.unwrap());
    assert_eq!(daemon.category().await, "browser");
    assert_eq!(daemon.catalog_error().await, None);
    daemon.record().await;
    assert!(daemon.points().await.unwrap() >= 1);
    daemon.set_category("text").await.unwrap();
    assert_eq!(daemon.category().await, "text");
    daemon.stop().await;
}

/// A watcher that looks after the second change must not find the number that it knows: what
/// it has read may be from between the two. And a change that changes nothing is none.
#[tokio::test]
async fn a_change_that_is_taken_back_is_told_all_the_same() {
    let daemon = Daemon::start().await;
    daemon.set_category("media").await.unwrap();
    let told = daemon.service.subscribe_state();
    let before = *told.borrow();
    daemon.set_category("text").await.unwrap();
    daemon.set_category("media").await.unwrap();
    let now = *told.borrow();
    assert!(now.applications() > before.applications(), "{now:?}");
    assert!(now.software() > before.software(), "{now:?}");
    assert_eq!(now.windows(), before.windows());
    daemon.set_category("media").await.unwrap();
    assert_eq!(*told.borrow(), now);
    daemon.stop().await;
}

/// A scan finds the programs again at every start, so nothing about them is written.
#[tokio::test]
async fn the_catalog_costs_no_write() {
    let daemon = Daemon::start().await;
    assert_eq!(daemon.catalog_error().await, None);
    daemon.service.settle_persistence().await;
    assert_eq!(daemon.service.databases.preferences.counts().committed, 0);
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
    daemon.runs_without_preferences().await;
    // The history is in a file of its own. It has a second point if a minute has begun since.
    daemon.record().await;
    assert!(matches!(daemon.points().await, Ok(1 | 2)));
    // Nothing has happened to the file.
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
    assert_eq!(
        daemon.points().await,
        Ok(1),
        "the history is in another file"
    );
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert!(reply.is_ok(), "{reply:?}");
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
async fn starting_empty_forgets_the_preferences_and_keeps_the_old_file() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    daemon.until_category("browser").await;
    let question = daemon.damage().await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert!(reply.is_ok(), "{reply:?}");
    let recovery = daemon.until(State::Ready).await.last_recovery.unwrap();
    assert_eq!(recovery.restored_from_ms, None);
    let kept = std::fs::read(&recovery.kept[0]).unwrap();
    assert!(kept.starts_with(b"not a database"));
    daemon.until_category("code").await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}

#[tokio::test]
async fn trying_again_replaces_nothing_and_takes_a_database_that_was_put_back() {
    let directory = used(true).await;
    // The last writes may still be in the file beside the database. That goes first: the store
    // looks as soon as the database is another one.
    let beside = directory.path().join("she3list.app.db-wal");
    let sound = [beside, database(directory.path())]
        .map(|file| (std::fs::read(&file).unwrap_or_default(), file));
    break_file(directory.path(), Problem::Damaged);
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let question = daemon.until(State::Broken).await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::TryAgain).await;
    assert_eq!(reply, Err(Refused::Said(NotChosen::StillBroken)));
    let still = daemon.until(State::Broken).await.question.unwrap();
    let file = std::fs::read(database(daemon.directory.path())).unwrap();
    assert!(file.starts_with(b"not a database"), "nothing was replaced");
    // The person puts a copy of their own back and says so. Each file is whole when it gets its
    // name, so nobody can see half of one.
    for (data, file) in sound {
        let draft = daemon.directory.path().join("draft");
        std::fs::write(&draft, data).unwrap();
        std::fs::rename(draft, file).unwrap();
    }
    let reply = daemon.choose(still.id, Choice::TryAgain).await;
    // The store may have seen that before it heard of it.
    let seen = reply == Err(Refused::Said(NotChosen::NotBroken));
    assert!(reply.is_ok() || seen, "{reply:?}");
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
    assert_eq!(reply, Err(Refused::Said(NotChosen::NoSnapshot)));
    let question = daemon.until(State::Broken).await.question.unwrap();
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert!(reply.is_ok(), "{reply:?}");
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
    assert_eq!(reply, Err(Refused::Said(NotChosen::NotBroken)));
    let question = daemon.damage().await.question.unwrap();
    // Another question was asked.
    let reply = daemon.choose(question.id - 1, Choice::StartEmpty).await;
    assert_eq!(reply, Err(Refused::Said(NotChosen::Outdated)));
    assert_eq!(daemon.service.persistence().state, State::Broken);
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert!(reply.is_ok(), "{reply:?}");
    daemon.until(State::Ready).await;
    // The second of two dialogs is answered after the first one.
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply, Err(Refused::Said(NotChosen::NotBroken)));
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
        // The history is in a file of its own, which another store opens.
        let owner = std::process::id().to_string();
        let owned = |now: &Persistence| {
            let history = now.parts.first();
            now.detail.contains(&owner) && history.is_some_and(|it| it.detail.contains(&owner))
        };
        changes.wait_for(of(owned)).await.unwrap().databases.clone()
    })
    .await;
    assert_eq!((told.state, told.retrying), (State::Without, true));
    assert!(told.question.is_none(), "there is nothing to choose");
    second.runs_without_preferences().await;
    second.runs_without_a_history().await;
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
        let behind = "UPDATE app__preferences SET category='browser'";
        let behind = vec![store::sql!(behind)];
        let storage = &daemon.service.databases.preferences;
        let ready = storage.ready().unwrap();
        storage.write(&ready, behind).await.unwrap();
        assert_eq!(daemon.category().await, "media", "not known in memory");
        daemon.faults.once(fault);
        let refused = daemon.set_category("text").await.unwrap_err();
        let refused = refusal::<NotChanged>(refused);
        assert_eq!(refused, Refused::Unknown(Unknown::Unconfirmed));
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
    let why = "resource history unavailable: there is no state directory to keep it in";
    let page = service.resource_history(ResourceHistoryParams::of("app"));
    assert_eq!(unavailable(page.await.unwrap_err()), why);
    let all = EnergyOverviewParams {
        since_ms: 0,
        limit: 10,
    };
    let energy = service.energy_overview(all).await;
    assert_eq!(unavailable(energy.unwrap_err()), why);
    let (question, choice) = (1, Choice::StartEmpty);
    let reply = service.choose_persistence(Choose { question, choice });
    assert_eq!(reply.await, Err(Refused::Said(NotChosen::Unavailable)));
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
    let service = ApplicationService::build_with(Databases::start(Some(config)));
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
        while service.databases.preferences.ready().is_err() {
            assert!(began.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(reading);
        messenger
    };
    within(messenger).await.unwrap();
    assert_eq!(changes.borrow().databases.state, State::Ready);
    service.shutdown().await;
}

/// The work goes on, but nobody can say yet that it was done.
#[tokio::test]
async fn an_answer_whose_work_outlasts_the_daemon_is_not_confirmed() {
    let daemon = Daemon::start_on(used(true).await, Faults::default()).await;
    let question = daemon.damage().await.question.unwrap();
    daemon.service.stop.send_replace(true);
    let reply = daemon.choose(question.id, Choice::StartEmpty).await;
    assert_eq!(reply, Err(Refused::Unknown(Unknown::Unconfirmed)));
    within(async {
        while daemon.service.databases.preferences.ready().is_err() {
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
    let storage = &daemon.service.databases.history;
    let mut changes = storage.changes().unwrap();
    // As another program does that finds something wrong with it.
    let marker = daemon.directory.path().join("she3list.apphistory.recover");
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

/// Garbage in the place of the history's file.
fn break_history(directory: &Path) {
    let garbage = directory.join("garbage");
    std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
    std::fs::rename(garbage, directory.join("she3list.apphistory.db")).unwrap();
}

/// Everything in the directory of the databases that has this in its name.
fn files(directory: &Path, part: &str) -> Vec<String> {
    let mut names = Vec::new();
    for folder in [directory.to_owned(), directory.join("snapshots")] {
        let entries = std::fs::read_dir(folder).into_iter().flatten();
        names.extend(entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()));
    }
    names.retain(|name| name.contains(part));
    names
}

/// The owner wants the usage on disk and in no copy. A damaged file is deleted, the graphs
/// begin empty, and nobody is asked anything.
#[tokio::test]
async fn a_damaged_history_begins_empty_and_refuses_no_preference() {
    for running in [false, true] {
        let directory = used(true).await;
        assert_eq!(
            files(directory.path(), "apphistory-"),
            [""; 0],
            "no snapshot"
        );
        if !running {
            break_history(directory.path());
        }
        let daemon = Daemon::start_on(directory, Faults::default()).await;
        let mut told = daemon.service.subscribe_persistence();
        if running {
            daemon.until(State::Ready).await;
            assert_eq!(daemon.points().await, Ok(1));
            break_history(daemon.directory.path());
        }
        let replaced = |now: &Persistence| {
            assert!(
                now.question.is_none() && now.state != State::Broken,
                "{now:?}"
            );
            let part = now.parts.first();
            part.is_some_and(|it| it.state == State::Ready && it.last_recovery.is_some())
        };
        // Preferences are changed while the other file is replaced.
        daemon.set_category("text").await.unwrap();
        let now = within(told.wait_for(of(replaced)))
            .await
            .unwrap()
            .databases
            .clone();
        assert_eq!((now.state, now.last_recovery), (State::Ready, None));
        assert_eq!(
            (now.parts.len(), now.parts[0].name.as_str()),
            (1, "history")
        );
        let recovery = now.parts[0].last_recovery.clone().unwrap();
        assert_eq!((recovery.restored_from_ms, recovery.kept.len()), (None, 0));
        assert_eq!(files(daemon.directory.path(), "unreadable"), [""; 0]);
        assert_eq!(daemon.points().await, Ok(0));
        daemon.record().await;
        assert_eq!(daemon.points().await, Ok(1));
        assert_eq!(daemon.category().await, "text");
        daemon.stop().await;
    }
}

/// The state names the file that is away. Each comes back by itself.
#[tokio::test]
async fn a_history_that_cannot_be_opened_is_named_and_refuses_no_preference() {
    let (faults, history) = (Faults::default(), Faults::default());
    history.always(Fault::Open);
    let directory = Arc::new(tempfile::tempdir().unwrap());
    let daemon = Daemon::start_apart(directory, faults, &history).await;
    let mut told = daemon.service.subscribe_persistence();
    let failed = |now: &Persistence| {
        now.state == State::Ready
            && (now.parts.first()).is_some_and(|it| it.detail != "the database is being opened")
    };
    let now = within(told.wait_for(of(failed)))
        .await
        .unwrap()
        .databases
        .clone();
    assert_eq!(
        (now.parts[0].name.as_str(), now.parts[0].state),
        ("history", State::Without)
    );
    assert!(now.parts[0].retrying && now.question.is_none());
    daemon.runs_without_a_history().await;
    daemon.set_category("media").await.unwrap();
    assert_eq!(daemon.catalog_error().await, None);
    history.clear();
    assert_eq!(daemon.until(State::Ready).await, Persistence::ready(None));
    daemon.record().await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}

/// Beyond plain damage the store asks a person, and remembers over a restart that it has.
/// Nobody is bothered with that about the usage: the daemon answers, once the usage is too old.
#[tokio::test]
async fn the_daemon_answers_a_question_about_the_history_itself() {
    let directory = used(true).await;
    let faults = Faults::default();
    (0..3).for_each(|_| faults.once(Fault::CheckPanics));
    let mut unsure = config(directory.path()).with_faults(&faults);
    unsure.retry = Duration::from_secs(60);
    // A daemon that was ended before it could answer.
    let earlier = Fixture::history(unsure, directory);
    let mut changes = earlier.storage.changes().unwrap();
    let asked = async {
        while !earlier.storage.is_asked_about() {
            changes.changed().await.unwrap();
        }
    };
    within(asked).await;
    let directory = earlier.close().await;
    assert_eq!(files(directory.path(), "apphistory.asked").len(), 1);
    break_history(directory.path());
    age_history(directory.path(), DAY * 7);

    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let mut told = daemon.service.subscribe_persistence();
    let replaced = |now: &Persistence| {
        assert!(now.question.is_none(), "{now:?}");
        assert!(now.state != State::Broken, "{now:?}");
        let part = now.parts.first();
        part.is_some_and(|it| it.state == State::Ready && it.last_recovery.is_some())
    };
    let now = within(told.wait_for(of(replaced)))
        .await
        .unwrap()
        .databases
        .clone();
    let recovery = now.parts[0].last_recovery.clone().unwrap();
    assert_eq!(recovery.kept, [""; 0], "the old file is deleted");
    assert_eq!(files(daemon.directory.path(), "apphistory.asked").len(), 0);
    assert_eq!(daemon.points().await, Ok(0));
    daemon.record().await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(daemon.category().await, "browser");
    daemon.stop().await;
}

/// On a disk that damages every file one empty database does not follow the other: the second
/// one is kept and looked at again and again. The history is away and the rest works, and it
/// comes back when the disk is sound.
#[tokio::test]
async fn a_history_that_is_damaged_every_time_is_not_replaced_all_the_time() {
    let history = Faults::default();
    let directory = used(true).await;
    history.always(Fault::CheckErrs);
    let daemon = Daemon::start_apart(directory, Faults::default(), &history).await;
    let mut told = daemon.service.subscribe_persistence();
    let replacements = daemon.service.databases.history.clone();
    let mut found = Vec::new();
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(5) {
        let last = replacements.state().last_recovery.map(|it| it.at_ms);
        if last.is_some() && found.last() != Some(&last) {
            found.push(last);
        }
        assert!(told.borrow_and_update().databases.question.is_none());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(found.len(), 1, "{found:?}");
    daemon.runs_without_a_history().await;
    daemon.set_category("text").await.unwrap();
    let part = daemon.service.persistence().parts[0].clone();
    assert!(part.state == State::Without && part.retrying, "{part:?}");
    history.clear();
    daemon.until(State::Ready).await;
    daemon.record().await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The history was written last so long ago.
fn age_history(directory: &Path, age: Duration) {
    let written = std::time::SystemTime::now() - age;
    for end in ["db", "db-wal"] {
        let file = directory.join(format!("she3list.apphistory.{end}"));
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(file) {
            file.set_modified(written).unwrap();
        }
    }
}

/// The engine fails on the file every time, and nobody knows whether anything is wrong with it.
/// For as long as it may have usage that is still shown it is kept and tried again, and the
/// daemon says so. When all of that is too old, the history begins empty.
#[tokio::test]
async fn a_history_is_given_up_only_when_everything_in_it_is_too_old() {
    let cases = [
        (Duration::ZERO, false),
        (DAY * 7 - Duration::from_secs(600), false),
        (DAY * 7, true),
    ];
    futures::future::join_all(cases.map(|(age, given_up)| async move {
        let history = Faults::default();
        let directory = used(true).await;
        age_history(directory.path(), age);
        history.always(Fault::CheckPanics);
        let daemon = Daemon::start_apart(directory, Faults::default(), &history).await;
        let part = daemon.until_history_is_away("").await;
        assert!(part.retrying, "{age:?}: {part:?}");
        longer_than_a_question().await;
        let storage = Arc::clone(&daemon.service.databases.history);
        if given_up {
            within(async {
                while storage.state().last_recovery.is_none() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await;
        } else {
            // Not while the store looks again just now.
            let part = daemon.until_history_is_away("keeps trying until 20").await;
            assert_eq!(part.last_recovery, None, "{age:?}: it was given up");
            assert!(part.retrying, "{age:?}: {part:?}");
            daemon.runs_without_a_history().await;
            daemon.set_category("text").await.unwrap();
        }
        history.clear();
        daemon.until(State::Ready).await;
        assert_eq!(daemon.points().await, Ok(usize::from(!given_up)), "{age:?}");
        daemon.stop().await;
    }))
    .await;
}

/// It answers for the history only: the preferences wait for the person.
#[tokio::test]
async fn the_daemon_never_answers_for_the_preferences() {
    let directory = used(true).await;
    break_file(directory.path(), Problem::Damaged);
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let question = daemon.until(State::Broken).await.question.unwrap();
    let storage = Arc::clone(&daemon.service.databases.preferences);
    within(storage.answer_unasked()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = daemon.service.persistence();
    assert_eq!(now.state, State::Broken);
    assert_eq!(now.question.unwrap().id, question.id);
    daemon.stop().await;
}

/// A change of one field is made to what is stored. If another database takes its place
/// before the write, the other fields of the old one do not come back with it.
#[tokio::test]
async fn a_change_made_to_a_database_that_is_gone_is_refused() {
    let daemon = Daemon::start_on(used(false).await, Faults::default()).await;
    daemon.until_category("browser").await;
    let held = daemon.service.settings.write().await;
    let service = Arc::clone(&daemon.service);
    let change = tokio::spawn(async move {
        let params = UpdateSettingsParams {
            target_id: EDITOR.into(),
            category: None,
            new_workspace: Some(true),
            autostart: None,
        };
        service.update_settings(params).await.map(drop)
    });
    within(async {
        while daemon.service.settings_updates.try_lock().is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let garbage = daemon.directory.path().join("garbage");
    std::fs::write(&garbage, "not a database".repeat(1000)).unwrap();
    std::fs::rename(garbage, database(daemon.directory.path())).unwrap();
    // The caretaker waits for the change that is under way, and tells nothing.
    let question = within(async {
        loop {
            if let Some(question) = daemon.service.persistence().question {
                break question.id;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let choice = Choice::StartEmpty;
    let answer = Choose { question, choice };
    within(daemon.service.databases.preferences.choose(answer))
        .await
        .unwrap();
    drop(held);
    let refused = within(change).await.unwrap().unwrap_err().to_string();
    assert!(
        refused.ends_with("; preferences cannot be saved"),
        "{refused}"
    );
    daemon.until_category("code").await;
    daemon.stop().await;
}

/// The engine fails when the file is first looked at, and once more when it is looked at
/// for an answer. That says nothing about the file: the usage in it is kept.
#[tokio::test]
async fn a_history_that_passing_errors_kept_away_is_not_given_up() {
    let history = Faults::default();
    let directory = used(true).await;
    // It looks three times before it believes a failure.
    (0..6).for_each(|_| history.once(Fault::CheckPanics));
    let daemon = Daemon::start_apart(directory, Faults::default(), &history).await;
    daemon.until(State::Ready).await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(daemon.service.persistence(), Persistence::ready(None));
    daemon.stop().await;
}

/// Another version of the engine opened this file last, as the store reads it.
fn another_engine(directory: &Path, file: &str) {
    let engine = directory.join(format!("{file}.engine"));
    std::fs::write(engine, "version=0.7.0\n").unwrap();
}

/// Longer than the daemon leaves a question about the usage open.
async fn longer_than_a_question() {
    tokio::time::sleep(Duration::from_secs(3)).await;
}

impl Daemon {
    /// What is said about the history, as soon as its file could not be opened.
    async fn until_history_is_away(&self, because: &str) -> Part {
        let mut told = self.service.subscribe_persistence();
        let away = |now: &Persistence| {
            assert!(now.question.is_none(), "{now:?}");
            let part = now.parts.first();
            now.state == State::Ready && part.is_some_and(|it| it.detail.contains(because))
        };
        let now = within(told.wait_for(of(away)))
            .await
            .unwrap()
            .databases
            .clone();
        assert_eq!(now.parts[0].state, State::Without);
        now.parts[0].clone()
    }
}

/// The owner gives such a file up as a damaged one: it is deleted with the files beside it,
/// the graphs begin empty, usage is recorded again, and the shell hears why.
#[tokio::test]
async fn a_history_of_another_engine_begins_empty_and_the_preferences_stay() {
    let directory = used(true).await;
    let main = directory.path().join("she3list.apphistory.db");
    break_history(directory.path());
    another_engine(directory.path(), "she3list.apphistory");
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let mut told = daemon.service.subscribe_persistence();
    // Until it is answered the file is there, for whoever goes back to the other version.
    let part = daemon.until_history_is_away("that Turso 0.7.0 wrote").await;
    assert!(part.retrying && part.detail.contains("going back to that version"));
    assert!(std::fs::read(&main).unwrap().starts_with(b"not a database"));
    daemon.set_category("text").await.unwrap();

    let begun = |now: &Persistence| {
        assert!(now.question.is_none(), "{now:?}");
        assert_eq!((now.state, &now.last_recovery), (State::Ready, &None));
        now.parts.first().is_some_and(|it| it.state == State::Ready)
    };
    let now = within(told.wait_for(of(begun)))
        .await
        .unwrap()
        .databases
        .clone();
    assert_eq!(
        (now.parts.len(), now.parts[0].name.as_str()),
        (1, "history")
    );
    let recovery = now.parts[0].last_recovery.clone().unwrap();
    assert_eq!((recovery.restored_from_ms, recovery.kept.len()), (None, 0));
    let reason = &recovery.reason;
    assert!(reason.contains("that Turso 0.7.0 wrote"), "{reason}");
    assert!(!reason.contains("going back"), "there is no file: {reason}");

    let directory = daemon.directory.path();
    for left in [
        "unreadable",
        "apphistory-",
        "apphistory.partial",
        "apphistory.asked",
    ] {
        assert_eq!(files(directory, left), [""; 0], "{left}");
    }
    assert!(!std::fs::read(&main).unwrap().starts_with(b"not a database"));
    assert_eq!(daemon.points().await, Ok(0));
    daemon.record().await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(daemon.category().await, "text");
    // It is a file of this version now, and nothing is given up at the next start.
    let daemon = Daemon::start_on(daemon.stop().await, Faults::default()).await;
    daemon.until(State::Ready).await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.until_category("text").await;
    daemon.stop().await;
}

/// The same cause in the other file is the person's matter, as before.
#[tokio::test]
async fn preferences_of_another_engine_wait_for_the_person() {
    let directory = used(true).await;
    break_file(directory.path(), Problem::OtherEngine);
    another_engine(directory.path(), "she3list.app");
    let before = std::fs::read(database(directory.path())).unwrap();
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let broken = daemon.until(State::Broken).await;
    let question = broken.question.clone().unwrap();
    assert_eq!(question.problem, Problem::OtherEngine);
    assert!(!question.deletes && !broken.retrying);
    assert!(question.detail.contains("going back to that version"));
    assert_eq!(
        question.choices,
        [
            Choice::RestoreSnapshot,
            Choice::StartEmpty,
            Choice::TryAgain
        ]
    );
    longer_than_a_question().await;
    let now = daemon.service.persistence();
    assert_eq!(
        (now.state, now.question.as_ref()),
        (State::Broken, Some(&question))
    );
    let after = std::fs::read(database(daemon.directory.path())).unwrap();
    assert!(before == after, "nobody chose anything");
    daemon.runs_without_preferences().await;
    assert_eq!(daemon.points().await, Ok(1));
    let reply = daemon.choose(question.id, Choice::RestoreSnapshot).await;
    assert!(reply.is_ok(), "{reply:?}");
    let recovery = daemon.until(State::Ready).await.last_recovery.unwrap();
    assert!(recovery.reason.contains("going back"), "the file is kept");
    assert!(std::fs::read(&recovery.kept[0]).unwrap() == before);
    daemon.until_category("media").await;
    daemon.stop().await;
}

/// The engine could not read the file and can when it looks for the last time. Nothing but
/// the contents shows the difference, so only the daemon's wait keeps the usage.
#[tokio::test]
async fn a_history_of_another_engine_that_can_be_read_after_all_is_kept() {
    use std::os::unix::fs::FileExt;
    let directory = used(true).await;
    let main = directory.path().join("she3list.apphistory.db");
    another_engine(directory.path(), "she3list.apphistory");
    let sound = std::fs::read(&main).unwrap();
    let written = std::fs::metadata(&main).unwrap().modified().unwrap();
    let put = |data: &[u8]| {
        let file = std::fs::OpenOptions::new().write(true).open(&main).unwrap();
        file.write_all_at(data, 0).unwrap();
        file.set_modified(written).unwrap();
    };
    put(&vec![0xa5; sound.len()]);
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    daemon.until_history_is_away("that Turso 0.7.0 wrote").await;
    // Time enough to delete it for a daemon that does not wait.
    tokio::time::sleep(Duration::from_millis(700)).await;
    put(&sound);
    daemon.until(State::Ready).await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(daemon.service.persistence(), Persistence::ready(None));
    daemon.stop().await;
}

/// Something is in the way of the copy that the store makes before it lets a new engine
/// near the file, as on a full disk. That says nothing about the file, so it is not given
/// up, however long it takes.
#[tokio::test]
async fn a_history_of_another_engine_that_cannot_be_copied_is_not_given_up() {
    let directory = used(true).await;
    another_engine(directory.path(), "she3list.apphistory");
    let in_the_way = directory
        .path()
        .join("snapshots/she3list.apphistory.partial.db");
    std::fs::create_dir(&in_the_way).unwrap();
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let part = daemon
        .until_history_is_away("no snapshot before the change")
        .await;
    assert!(part.retrying, "{part:?}");
    longer_than_a_question().await;
    daemon.runs_without_a_history().await;
    std::fs::remove_dir(&in_the_way).unwrap();
    daemon.until(State::Ready).await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(daemon.service.persistence(), Persistence::ready(None));
    daemon.stop().await;
}

/// A second daemon has the file open. That is no reason to give it up either, whatever
/// version is written down beside it.
#[tokio::test]
async fn a_history_of_another_engine_that_is_in_use_is_not_given_up() {
    let first = Daemon::start_on(used(true).await, Faults::default()).await;
    first.until(State::Ready).await;
    another_engine(first.directory.path(), "she3list.apphistory");
    let second = Daemon::start_on(Arc::clone(&first.directory), Faults::default()).await;
    let owner = std::process::id().to_string();
    let told = within(async {
        let mut changes = second.service.subscribe_persistence();
        let owned =
            |now: &Persistence| (now.parts.first()).is_some_and(|it| it.detail.contains(&owner));
        changes.wait_for(of(owned)).await.unwrap().databases.clone()
    })
    .await;
    assert!(told.parts[0].retrying, "{told:?}");
    longer_than_a_question().await;
    second.runs_without_a_history().await;
    assert_eq!(first.points().await, Ok(1));
    first.stop().await;
    second.until(State::Ready).await;
    assert_eq!(second.points().await, Ok(1));
    assert_eq!(second.service.persistence(), Persistence::ready(None));
    second.stop().await;
}

/// A change writes its own field. What the database has in the others stays, also if
/// memory never heard of it.
#[tokio::test]
async fn a_change_leaves_the_other_field_as_it_is_stored() {
    let daemon = Daemon::start().await;
    daemon.set_category("media").await.unwrap();
    let storage = &daemon.service.databases.preferences;
    let behind = "UPDATE app__preferences SET category='browser'";
    let ready = storage.ready().unwrap();
    let behind = vec![store::sql!(behind)];
    storage.write(&ready, behind).await.unwrap();
    let change = UpdateSettingsParams {
        target_id: EDITOR.into(),
        new_workspace: Some(true),
        ..Default::default()
    };
    daemon.service.update_settings(change).await.unwrap();
    let daemon = Daemon::start_on(daemon.stop().await, Faults::default()).await;
    daemon.until_category("browser").await;
    daemon.stop().await;
}

/// A directory as a killed daemon leaves it, whose log was deleted before the next start: a
/// point of the history is in its database, and another one was only in the log.
async fn without_its_log() -> Arc<TempDir> {
    let directory = with_its_log_away().await;
    std::fs::remove_file(away(directory.path())).unwrap();
    directory
}

/// Where the log of the history is for as long as it is not beside its database.
fn away(directory: &Path) -> PathBuf {
    directory.join("away")
}

fn history_log(directory: &Path) -> PathBuf {
    directory.join("she3list.apphistory.db-wal")
}

impl Daemon {
    /// Leave the files of the history as they are while the daemon uses them.
    async fn stop_as_if_killed(self) -> Arc<TempDir> {
        let directory = self.directory.path().to_owned();
        let killed = ["db", "engine", "written", "db-wal"].map(|end| {
            let file = directory.join(format!("she3list.apphistory.{end}"));
            (std::fs::read(&file).unwrap(), file)
        });
        assert!(!killed[3].0.is_empty(), "nothing would be missing");
        let directory = self.stop().await;
        for (contents, file) in killed {
            // The same files, as they were before the end put the log into them.
            std::fs::write(file, contents).unwrap();
        }
        directory
    }
}

/// The same, and the log is not deleted but moved away.
async fn with_its_log_away() -> Arc<TempDir> {
    let daemon = Daemon::start().await;
    daemon.record_ago(10).await;
    let daemon = Daemon::start_on(daemon.stop().await, Faults::default()).await;
    daemon.until(State::Ready).await;
    daemon.record_ago(5).await;
    assert_eq!(daemon.points().await, Ok(2), "and it is stored now");
    let directory = daemon.stop_as_if_killed().await;
    std::fs::rename(history_log(directory.path()), away(directory.path())).unwrap();
    directory
}

impl Daemon {
    /// Nothing is away and nobody is waited for.
    async fn until_history_answers(&self) {
        let storage = &self.service.databases.history;
        let mut changes = storage.changes().unwrap();
        let answers = changes.wait_for(|_| storage.ready().is_ok());
        drop(within(answers).await.unwrap());
    }

    /// The history goes on without its last changes, and says so. It was never replaced.
    async fn until_history_went_on(&self) {
        let mut told = self.service.subscribe_persistence();
        let went_on = |now: &Persistence| {
            assert!(now.question.is_none(), "{now:?}");
            let part = now.parts.first();
            assert!(part.is_none_or(|it| it.last_recovery.is_none()), "{now:?}");
            part.is_some_and(|it| it.state == State::Ready && it.detail.contains("are lost"))
        };
        within(told.wait_for(of(went_on))).await.unwrap();
    }
}

/// Only the last changes of the usage are gone with the log. The daemon goes on without them
/// at once, and does not begin empty.
#[tokio::test]
async fn a_history_without_its_log_goes_on_without_the_last_changes() {
    let daemon = Daemon::start_on(without_its_log().await, Faults::default()).await;
    // Whoever asks in this moment waits for it and is not refused.
    assert_eq!(daemon.points().await, Ok(1));
    daemon.until_history_went_on().await;
    daemon.record().await;
    assert_eq!(daemon.points().await, Ok(2));
    // It was said, and there is nothing to ask about at the next start.
    let daemon = Daemon::start_on(daemon.stop().await, Faults::default()).await;
    daemon.until(State::Ready).await;
    assert_eq!(daemon.points().await, Ok(2));
    assert_eq!(daemon.service.persistence(), Persistence::ready(None));
    daemon.stop().await;
}

/// The engine fails on the file first, so that nobody knows that only the log is missing. When
/// that has passed, the answer is the one for the log, and the wait for the other one is over.
#[tokio::test]
async fn a_history_without_its_log_is_kept_when_the_engine_failed_on_it_first() {
    let history = Faults::default();
    (0..3).for_each(|_| history.once(Fault::CheckPanics));
    let directory = without_its_log().await;
    let daemon = Daemon::start_apart(directory, Faults::default(), &history).await;
    daemon.until_history_went_on().await;
    assert_eq!(daemon.points().await, Ok(1));
    daemon.stop().await;
}

/// The log comes back when the daemon has gone on without it. It is older than the database by
/// now and is not read, and what is in it is nowhere else, so it gets another name and stays for
/// seven days. The daemon says which name and until when, for as long as it is there.
#[tokio::test]
async fn a_history_log_that_comes_back_too_late_is_kept_and_named() {
    for writes in [false, true] {
        let directory = with_its_log_away().await;
        let old = std::fs::read(away(directory.path())).unwrap();
        let daemon = Daemon::start_on(directory, Faults::default()).await;
        daemon.until_history_went_on().await;
        if writes {
            daemon.record().await;
        }
        let directory = daemon.stop().await;
        std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
        let mut daemon = Daemon::start_on(directory, Faults::default()).await;
        for _ in 0..2 {
            daemon.until_history_answers().await;
            assert_eq!(daemon.points().await, Ok(1 + usize::from(writes)));
            let kept: Vec<_> = files(daemon.directory.path(), "apphistory")
                .into_iter()
                .filter(|name| std::fs::read(daemon.directory.path().join(name)).unwrap() == old)
                .collect();
            assert_eq!(kept.len(), 1, "{writes}: the old log is gone");
            daemon.service.settle_persistence().await;
            let told = daemon.service.persistence();
            assert_eq!(told.question, None);
            let part = told.parts.first().expect("something to say");
            assert_eq!(part.state, State::Ready);
            assert!(part.detail.contains(&kept[0]), "{part:?}");
            assert!(part.detail.contains("and then deleted"), "{part:?}");
            assert_eq!(part.last_recovery, None);
            daemon = Daemon::start_on(daemon.stop().await, Faults::default()).await;
        }
        daemon.stop().await;
    }
}

/// The daemon does not wait as it does before it gives a file up: the history is used at once
/// without that log. So it does if its own log had that name and is gone as well, and if the log
/// is that of a database that somebody has put another one in the place of. Of that nothing may be
/// kept, so its log is deleted.
#[tokio::test]
async fn a_history_goes_on_at_once_without_a_log_that_is_not_its_own() {
    for beside in ["an older one", "its own is gone", "another database"] {
        let mut directory = with_its_log_away().await;
        let (away, log) = (away(directory.path()), history_log(directory.path()));
        let old = std::fs::read(&away).unwrap();
        let rows = if beside == "another database" {
            let other = used(false).await;
            break_history(directory.path());
            let [from, to] =
                [&other, &directory].map(|it| it.path().join("she3list.apphistory.db"));
            std::fs::copy(from, to).unwrap();
            1
        } else {
            let daemon = Daemon::start_on(directory, Faults::default()).await;
            daemon.until_history_went_on().await;
            daemon.record().await;
            directory = if beside == "its own is gone" {
                daemon.stop_as_if_killed().await
            } else {
                daemon.stop().await
            };
            if beside == "its own is gone" { 1 } else { 2 }
        };
        std::fs::rename(&away, &log).unwrap();

        let fixture = Fixture::patient(directory);
        let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
        fixture.ready().await;
        let points = "SELECT timestamp_ms FROM apphistory__resource_points";
        assert_eq!(fixture.sql(points).await.len(), rows, "{beside}");
        let state = fixture.storage.state();
        assert_eq!(state.last_recovery, None, "{beside}");
        let held: Vec<_> = files(fixture.directory.path(), "apphistory")
            .into_iter()
            .filter(|name| std::fs::read(fixture.directory.path().join(name)).unwrap() == old)
            .collect();
        if beside == "another database" {
            assert_eq!(held, [""; 0], "{beside}");
            assert!(state.detail.contains("is deleted"), "{beside}: {state:?}");
        } else {
            assert_eq!(held.len(), 1, "{beside}: {held:?}");
            assert!(state.detail.contains(&held[0]), "{beside}: {state:?}");
        }
        unasked.abort();
    }
}

/// The history is damaged, and the log of the one before is still beside it. The daemon answers
/// that question at once, and only then the store finds the damage. By itself it would begin an
/// empty history, but somebody has answered, so it asks. The daemon gives the answer that it
/// has for damage: nothing in such a file can be shown, so there is nothing to wait for. Also if
/// it ended in between.
#[tokio::test]
async fn a_damaged_history_begins_empty_also_if_an_old_log_is_found_first() {
    for restarts in [false, true] {
        let directory = with_its_log_away().await;
        break_history(directory.path());
        std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
        let mut fixture = Fixture::patient(directory);
        if restarts {
            let namespace = fixture.namespace().clone();
            within(async {
                while namespace.broken().is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            let found = namespace.broken().unwrap();
            assert_eq!(found.problem, store::Problem::ForeignLog);
            assert!(namespace.go_on_without_log(found.found_ms).await.is_err());
            let found = namespace.broken().unwrap();
            assert_eq!(found.problem, store::Problem::Damaged);
            fixture.storage.shutdown(LONG).await;
            fixture = Fixture::with(Arc::clone(&fixture.directory), Faults::default());
        }
        let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
        fixture.ready().await;
        let points = "SELECT timestamp_ms FROM apphistory__resource_points";
        assert_eq!(fixture.sql(points).await.len(), 0, "{restarts}");
        let recovery = fixture.storage.state().last_recovery;
        assert_eq!(recovery.expect("it was replaced").kept, [""; 0]);
        unasked.abort();
    }
}

/// The history was replaced so long ago.
fn replaced_before(directory: &Path, age: Duration) -> i64 {
    let since = std::time::SystemTime::now() - age;
    let since = since.duration_since(std::time::UNIX_EPOCH).unwrap();
    let report = directory.join("she3list.apphistory.last-recovery");
    let at_ms = i64::try_from(since.as_millis()).unwrap();
    std::fs::write(report, format!("at_ms={at_ms}\nreason=a bad page\n")).unwrap();
    at_ms
}

/// A history was replaced and is damaged again. If the store finds that by itself it begins an
/// empty one at once, also a day later: nothing in such a file can be shown. If it finds it
/// after an answer about the log, the daemon does the same, except in the first seven days.
/// Then it is the disk, and the file may be read again: it is kept for as long as what is in it
/// may be shown.
#[tokio::test]
async fn a_history_that_was_replaced_and_is_damaged_again() {
    for (found, replaced, written) in [
        ("by itself", DAY, Duration::ZERO),
        ("by itself", DAY * 8, Duration::ZERO),
        ("after an answer", DAY * 8, Duration::ZERO),
        ("after an answer", DAY, DAY * 7),
    ] {
        let case = format!("{found}, {replaced:?}, {written:?}");
        let directory = with_its_log_away().await;
        break_history(directory.path());
        if found == "after an answer" {
            std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
        }
        age_history(directory.path(), written);
        let before = replaced_before(directory.path(), replaced);
        let fixture = Fixture::patient(directory);
        assert_eq!(fixture.storage.replaced_ms(), Some(before), "{case}");
        let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
        fixture.ready().await;
        let points = "SELECT timestamp_ms FROM apphistory__resource_points";
        assert_eq!(fixture.sql(points).await.len(), 0, "{case}");
        assert!(fixture.storage.replaced_ms() > Some(before), "{case}");
        unasked.abort();
    }
}

/// The disk damages the history a day after it was replaced, and the store finds that after an
/// answer about the log. The history is kept, and is there with everything when the disk works.
/// If the log was that of another database and is deleted, the daemon says so meanwhile.
#[tokio::test]
async fn a_history_on_a_bad_disk_is_kept_also_if_an_old_log_is_found_first() {
    for (beside, rows) in [("an older one", 2), ("that of another database", 1)] {
        on_a_bad_disk(beside, rows).await;
    }
}

async fn on_a_bad_disk(beside: &str, rows: usize) {
    let mut directory = with_its_log_away().await;
    if beside == "an older one" {
        let daemon = Daemon::start_on(directory, Faults::default()).await;
        daemon.until_history_went_on().await;
        daemon.record().await;
        directory = daemon.stop().await;
    } else {
        let other = used(false).await;
        break_history(directory.path());
        let [from, to] = [&other, &directory].map(|it| it.path().join("she3list.apphistory.db"));
        std::fs::copy(from, to).unwrap();
    }
    std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
    let before = replaced_before(directory.path(), DAY);
    let faults = Faults::default();
    faults.always(Fault::CheckErrs);
    let fixture = Fixture::with(directory, faults);
    let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
    within(async {
        while !fixture.storage.state().detail.contains("keeps trying") {
            assert_eq!(fixture.storage.replaced_ms(), Some(before), "given up");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    let deleted = fixture.storage.state().detail.contains("is deleted");
    assert_eq!(deleted, beside != "an older one", "{beside}");
    longer_than_a_question().await;
    assert_eq!(fixture.storage.replaced_ms(), Some(before), "given up");
    fixture.faults.clear();
    fixture.ready().await;
    let points = "SELECT timestamp_ms FROM apphistory__resource_points";
    assert_eq!(fixture.sql(points).await.len(), rows, "{beside}");
    unasked.abort();
}

/// The log of the database that is gone is deleted, and then the disk fails, so the one in its
/// place cannot be opened at first. That is no question. The daemon says what it has deleted.
#[tokio::test]
async fn a_deleted_log_is_told_while_the_history_cannot_be_opened() {
    let directory = with_its_log_away().await;
    let other = used(false).await;
    break_history(directory.path());
    let [from, to] = [&other, &directory].map(|it| it.path().join("she3list.apphistory.db"));
    std::fs::copy(from, to).unwrap();
    std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
    let faults = Faults::default();
    faults.once(Fault::DeletedLogNotSynced);
    let mut slow = config(directory.path()).with_faults(&faults);
    slow.retry = Duration::from_secs(2);
    let fixture = Fixture::history(slow, directory);
    let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
    let state = within(async {
        loop {
            let state = fixture.storage.state();
            if state.detail.contains("injected fault") {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!((state.state, &state.question), (State::Without, &None));
    assert!(state.detail.contains("is deleted"), "{state:?}");
    fixture.ready().await;
    let state = fixture.storage.state();
    assert!(state.detail.contains("is deleted"), "{state:?}");
    unasked.abort();
}

/// The engine fails on the file until the daemon gives it up, and the store looks at it only
/// once more before it would delete it. By then the engine works, and only the log is missing.
/// That is another question, and it has another answer.
#[tokio::test]
async fn a_history_is_not_given_up_if_the_last_look_finds_only_its_log_missing() {
    let directory = without_its_log().await;
    age_history(directory.path(), DAY * 7);
    let history = Faults::default();
    (0..3).for_each(|_| history.once(Fault::CheckPanics));
    let mut slow = config(directory.path()).with_faults(&history);
    // No look between the question and the answer.
    slow.retry = Duration::from_secs(60);
    let fixture = Fixture::history(slow, directory);
    let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
    fixture.ready().await;
    let rows = "SELECT timestamp_ms FROM apphistory__resource_points";
    assert_eq!(fixture.sql(rows).await.len(), 1, "a sound history is gone");
    let state = fixture.storage.state();
    assert_eq!(state.last_recovery, None);
    assert!(state.detail.contains("are lost"), "{state:?}");
    unasked.abort();
}

/// Somebody has made a directory in the place of a file that the engine makes. The history is
/// away until it is gone, for however long. It is not given up, and neither is what is in there.
#[tokio::test]
async fn a_directory_beside_the_history_costs_nothing() {
    let directory = used(false).await;
    let place = directory.path().join("she3list.apphistory.db-tshm");
    std::fs::create_dir(&place).unwrap();
    std::fs::write(place.join("letter"), "a letter").unwrap();
    let daemon = Daemon::start_on(directory, Faults::default()).await;
    let part = daemon.until_history_is_away("directory").await;
    assert!(part.retrying, "{part:?}");
    longer_than_a_question().await;
    daemon.runs_without_a_history().await;
    let letter = std::fs::read_to_string(place.join("letter"));
    assert_eq!(letter.unwrap(), "a letter");
    std::fs::remove_dir_all(place).unwrap();
    daemon.until_history_answers().await;
    assert_eq!(daemon.points().await, Ok(1));
    assert_eq!(
        daemon.service.databases.history.state(),
        Persistence::ready(None)
    );
    daemon.stop().await;
}

/// The log is back just before the daemon goes on without it. So nothing is lost, and nobody is
/// told that something was.
#[tokio::test]
async fn nothing_is_called_lost_if_the_log_came_back_in_time() {
    let directory = with_its_log_away().await;
    let mut slow = config(directory.path());
    // The store does not see by itself that the log is back.
    slow.retry = Duration::from_secs(60);
    let fixture = Fixture::history(slow, Arc::clone(&directory));
    let mut changes = fixture.storage.changes().unwrap();
    within(changes.wait_for(|_| fixture.storage.is_asked_about()))
        .await
        .unwrap();
    std::fs::rename(away(directory.path()), history_log(directory.path())).unwrap();
    let unasked = tokio::spawn(Arc::clone(&fixture.storage).answer_unasked());
    fixture.ready().await;
    let rows = "SELECT timestamp_ms FROM apphistory__resource_points";
    assert_eq!(fixture.sql(rows).await.len(), 2);
    assert_eq!(fixture.storage.state(), Persistence::ready(None));
    unasked.abort();
}
