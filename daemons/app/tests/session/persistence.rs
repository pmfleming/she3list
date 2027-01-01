//! The daemon's database as somebody on the socket meets it: the real process, killed,
//! started again, and with a file that is broken.
use super::support::{
    DEADLINE, Peer, Session, no, peer::Watching, query, refresh, row, tool, within,
};
use anyhow::{Context, Result, ensure};
use app_api::{
    applications::{
        CatalogChanged, ChoosePersistence, History, Persistence, PersistenceChanged,
        ResourcesChanged, UpdateSettings,
    },
    model::ResourceHistoryPoint,
    params::{QueryParams, ResourceHistoryParams, UpdateSettingsParams},
    refusals::NotChanged,
};
use shelllist_daemon_core::{
    persistence::{self, Choice, Choose, NotChosen, Problem, State},
    socket::{Answer, Refused},
};
use std::{fs, time::Duration};
use tokio::time::{sleep, timeout};

const OK: &str = "ok.desktop";

async fn category(peer: &mut Peer) -> Result<String> {
    let query_ok = QueryParams {
        query: "ok".into(),
        ..QueryParams::default()
    };
    let page = query(peer, &query_ok).await?;
    Ok(row(&page, OK)?.identity.category.clone())
}

async fn until_category(peer: &mut Peer, wanted: impl Fn(&str) -> bool) -> Result<String> {
    within(async || Ok(Some(category(peer).await?).filter(|it| wanted(it)))).await
}

async fn change_category(peer: &mut Peer, category: &str) -> Result<Answer<(), NotChanged>> {
    let change = UpdateSettingsParams {
        target_id: OK.into(),
        category: Some(Some(category.into())),
        ..UpdateSettingsParams::default()
    };
    Ok(peer.call::<UpdateSettings>(&change).await?.map(drop))
}

async fn set_category(peer: &mut Peer, category: &str) -> Result<()> {
    change_category(peer, category).await?.map_err(no)
}

async fn states(peer: &mut Peer) -> Result<Watching<PersistenceChanged>> {
    peer.watch::<PersistenceChanged>(&()).await
}

#[tokio::test]
async fn a_damaged_database_is_asked_about_and_answered_over_the_socket() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    set_category(&mut peer, "media").await?;
    let ready = peer.call::<Persistence>(&()).await?.map_err(no)?;
    assert_eq!(ready, persistence::Persistence::ready(None));
    drop(peer);
    session.shutdown().await?;
    // The first one is taken soon after the first start, but not at a certain moment.
    let snapshots = session.state_path("she3list/snapshots");
    if snapshots.exists() {
        fs::remove_dir_all(snapshots)?;
    }
    let database = session.state_path("she3list/she3list.app.db");
    fs::write(&database, "not a database".repeat(1000))?;
    session.start_after_shutdown().await?;

    let mut shell = session.peer().await?;
    let mut old = session.peer().await?;
    let mut catalog = old.watch::<CatalogChanged>(&()).await?;
    let before = catalog.state().await?;
    // The state comes at once, and again when it changes.
    let mut states = states(&mut shell).await?;
    let broken = states.until(|now| {
        assert!(
            matches!(now.state, State::Broken | State::Without),
            "{now:?}"
        );
        now.state == State::Broken
    });
    let question = broken.await?.question.context("a question")?;
    assert_eq!(question.problem, Problem::Damaged);
    assert_eq!(question.snapshot_ms, None);
    assert_eq!(question.choices, [Choice::StartEmpty, Choice::TryAgain]);

    // The launcher works, and says what does not.
    assert_eq!(category(&mut old).await?, "shell");
    let refused = change_category(&mut old, "text").await?;
    assert_eq!(refused, Err(Refused::Said(NotChanged::NotStored)));
    let history = old.call::<History>(&ResourceHistoryParams::of(OK)).await?;
    history.map_err(no).context("it is in another file")?;

    let mut answer = async |question, choice| {
        let answer = Choose { question, choice };
        shell.call::<ChoosePersistence>(&answer).await
    };
    let late = answer(1, Choice::StartEmpty).await?;
    assert_eq!(late, Err(Refused::Said(NotChosen::Outdated)));
    let wrong = answer(question.id, Choice::RestoreSnapshot).await?;
    assert_eq!(wrong, Err(Refused::Said(NotChosen::NoSnapshot)));
    ensure!(fs::read(&database)?.starts_with(b"not a database"));

    let done = answer(question.id, Choice::StartEmpty).await?.map_err(no)?;
    assert_eq!(done.state, State::Ready, "{done:?}");
    let recovery = done.last_recovery.context("a recovery")?;
    ensure!(fs::read(&recovery.kept[0])?.starts_with(b"not a database"));
    states.until(|now| now.state == State::Ready).await?;
    set_category(&mut old, "text").await?;
    catalog.until(|now| *now != before).await?;
    session.shutdown().await
}

/// Killed, and its log deleted before it starts again: the file is sound, and the last changes
/// are gone. Nobody decides that alone, so the person is asked, and hears what is missing.
#[tokio::test]
async fn a_log_that_is_missing_after_a_kill_is_asked_about() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    set_category(&mut peer, "media").await?;
    drop(peer);
    session.kill().await?;
    let log = session.state_path("she3list/she3list.app.db-wal");
    ensure!(fs::metadata(&log)?.len() > 0, "nothing would be missing");
    fs::remove_file(log)?;
    session.start_after_shutdown().await?;

    let mut shell = session.peer().await?;
    let mut states = states(&mut shell).await?;
    let broken = states.until(|now| now.state == State::Broken).await?;
    let question = broken.question.context("a question")?;
    assert_eq!(question.problem, Problem::MissingLog);
    ensure!(question.detail.contains("are missing"), "{question:?}");
    // The first snapshot is taken at no certain moment.
    let choices = [
        Choice::RestoreSnapshot,
        Choice::StartEmpty,
        Choice::TryAgain,
    ];
    let restore = question.snapshot_ms.is_some();
    assert_eq!(question.choices, choices[usize::from(!restore)..]);
    let answer = Choose {
        question: question.id,
        choice: Choice::TryAgain,
    };
    let answered = shell.call::<ChoosePersistence>(&answer).await?;
    assert_eq!(answered.map_err(no)?.state, State::Ready);
    set_category(&mut shell, "text").await?;
    session.shutdown().await
}

/// What the daemon says on its standard error from its next start on goes into this file.
fn journal(session: &mut Session) -> Result<std::path::PathBuf> {
    let path = session.root.path().join("journal");
    session.write_errors_to(fs::File::create(&path)?);
    Ok(path)
}

/// A program that runs as the application [`OK`], until this is dropped.
async fn run_ok(session: &Session, peer: &mut Peer) -> Result<tokio::process::Child> {
    let app = tokio::process::Command::new(tool("sleep")?)
        .arg("120")
        .kill_on_drop(true)
        .spawn()?;
    let pid = app.id().context("it runs")?;
    session.compositor.set(&format!(
        r#"[{{"address":"0x123","class":"ok","pid":{pid},"workspace":{{"id":1,"name":"1"}}}}]"#
    ));
    refresh(peer).await?;
    Ok(app)
}

async fn points(peer: &mut Peer) -> Result<Vec<ResourceHistoryPoint>> {
    let page = peer.call::<History>(&ResourceHistoryParams::of(OK)).await?;
    Ok(page.map_err(no)?.points)
}

/// The same for the usage, which is worth no question: only the last changes are lost. The
/// daemon goes on without them at once and says so, in the journal and on the socket, and the
/// older usage is there. It never begins empty because of that.
#[tokio::test]
async fn a_history_without_its_log_is_kept_and_nobody_is_asked() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let mut app = run_ok(&session, &mut peer).await?;
    let measured = async |peer: &mut Peer, more_than: usize| {
        let mut readings = peer.watch::<ResourcesChanged>(&()).await?;
        within(async || {
            readings.state().await?;
            let now = points(peer).await?;
            Ok(Some(now).filter(|now| now.len() > more_than))
        })
        .await
    };
    measured(&mut peer, 0).await?;
    session.compositor.set("[]");
    app.kill().await?;
    drop(peer);
    session.shutdown().await?;

    // Nothing of it runs now, so this is what the database itself has.
    session.start_after_shutdown().await?;
    let mut peer = session.peer().await?;
    let old = points(&mut peer).await?;
    ensure!(!old.is_empty());
    let mut app = run_ok(&session, &mut peer).await?;
    measured(&mut peer, old.len()).await?;
    drop(peer);
    session.kill().await?;
    session.compositor.set("[]");
    app.kill().await?;
    let log = session.state_path("she3list/she3list.apphistory.db-wal");
    ensure!(fs::metadata(&log)?.len() > 0, "nothing would be missing");
    fs::remove_file(log)?;
    let journal = journal(&mut session)?;
    session.start_after_shutdown().await?;

    let mut peer = session.peer().await?;
    let goes_on = |now: &persistence::Persistence| {
        assert_eq!(now.question, None);
        assert_ne!(now.state, State::Broken);
        let part = now.parts.first();
        part.is_some_and(|it| it.state == State::Ready)
    };
    let now = states(&mut peer).await?.until(goes_on).await?;
    let part = &now.parts[0];
    assert_eq!(part.name, app_api::PERSISTENCE_HISTORY);
    assert_eq!(part.last_recovery, None, "nothing was replaced");
    ensure!(part.detail.contains("last changes are lost"), "{part:?}");
    // It is written when the store has said so, which may be a moment after it is told.
    within(async || {
        let said = fs::read_to_string(&journal)?;
        Ok(said
            .contains("goes on without its last changes")
            .then_some(()))
    })
    .await?;
    assert_eq!(points(&mut peer).await?, old);
    session.shutdown().await
}

/// The daemon is killed while a change of a preference is under way. What it confirmed
/// before is there afterwards, and of the change without an answer all or nothing.
#[tokio::test]
async fn a_daemon_killed_during_a_write_loses_nothing_it_confirmed() -> Result<()> {
    const CATEGORIES: [&str; 4] = ["media", "text", "browser", "code"];
    let mut session = Session::start(true).await?;
    for wait in [0_u64, 1, 2, 3, 5, 8, 13] {
        let mut peer = session.peer().await?;
        // One change after the other without a pause, until there is no answer.
        set_category(&mut peer, CATEGORIES[0]).await?;
        let mut confirmed = 0;
        let changes = async {
            while let Ok(reply) = change_category(&mut peer, CATEGORIES[(confirmed + 1) % 4]).await
            {
                assert_eq!(reply, Ok(()));
                confirmed += 1;
            }
        };
        let ((), killed) = tokio::join!(changes, async {
            sleep(Duration::from_millis(20 + wait)).await;
            session.crash()
        });
        killed?;
        session.crash_restart().await?;
        let mut peer = session.peer().await?;
        let ready = |now: &persistence::Persistence| {
            assert_ne!(now.state, State::Broken, "{now:?}");
            now.state == State::Ready
        };
        states(&mut peer).await?.until(ready).await?;
        // The preferences may arrive after the first query.
        let found = until_category(&mut peer, |it| it != "shell").await?;
        let expected = [CATEGORIES[confirmed % 4], CATEGORIES[(confirmed + 1) % 4]];
        ensure!(
            expected.contains(&found.as_str()),
            "{found} after {confirmed} changes, not one of {expected:?}"
        );
    }
    session.shutdown().await
}

/// It cannot have the socket, so it ends, and the first one keeps its database.
#[tokio::test]
async fn a_second_daemon_ends_and_the_first_one_goes_on() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut second = session.another_daemon()?;
    let status = timeout(DEADLINE, second.wait()).await??;
    ensure!(!status.success(), "two daemons run on the same files");
    let mut peer = session.peer().await?;
    set_category(&mut peer, "media").await?;
    session.shutdown().await
}

/// The usage history has a file of its own. If that is damaged it begins empty, nobody is
/// asked, and what the person chose stays.
#[tokio::test]
async fn a_damaged_history_begins_empty_and_the_preferences_stay() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    set_category(&mut peer, "media").await?;
    drop(peer);
    session.shutdown().await?;
    let directory = session.state_path("she3list");
    let history = directory.join("she3list.apphistory.db");
    fs::write(&history, "not a database".repeat(1000))?;
    session.start_after_shutdown().await?;

    let mut shell = session.peer().await?;
    let ready = |now: &persistence::Persistence| {
        assert_eq!(now.question, None);
        now.state == State::Ready && now.parts[0].state == State::Ready
    };
    let now = states(&mut shell).await?.until(ready).await?;
    let part = &now.parts[0];
    assert_eq!(part.name, app_api::PERSISTENCE_HISTORY);
    let recovery = part.last_recovery.as_ref().context("a recovery")?;
    assert!(recovery.kept.is_empty(), "{now:?}");
    let page = shell
        .call::<History>(&ResourceHistoryParams::of(OK))
        .await?;
    assert_eq!(page.map_err(no)?.points, []);
    until_category(&mut shell, |it| it == "media").await?;
    let snapshots = fs::read_dir(directory.join("snapshots"));
    for entry in fs::read_dir(&directory)?.chain(snapshots.into_iter().flatten()) {
        let name = entry?.file_name().into_string().unwrap();
        // Neither the damaged file under another name nor a snapshot of the history.
        ensure!(
            !name.contains("unreadable") && !name.contains("apphistory-"),
            "{name}"
        );
    }
    ensure!(!fs::read(history)?.starts_with(b"not a database"));
    session.terminate().await
}

/// Nothing is carried over from the databases of the earlier version, and nobody opens,
/// moves or deletes them.
#[tokio::test]
async fn the_files_of_the_earlier_version_are_left_alone() -> Result<()> {
    let mut session = Session::start(true).await?;
    session.shutdown().await?;
    let directory = session.state_path("app-daemon");
    ensure!(!directory.exists(), "nothing is written there any more");
    fs::create_dir(&directory)?;
    let files = [
        "software-catalog-turso-v1.db",
        "resource-history-turso-v1.db",
        "resource-history-turso-v1.db-wal",
    ]
    .map(|name| directory.join(name));
    for file in &files {
        fs::write(file, "what the person had before")?;
    }
    session.start_after_shutdown().await?;
    let mut peer = session.peer().await?;
    set_category(&mut peer, "media").await?;
    drop(peer);
    session.shutdown().await?;
    for file in &files {
        assert_eq!(fs::read(file)?, b"what the person had before");
    }
    assert_eq!(fs::read_dir(&directory)?.count(), files.len());
    Ok(())
}
