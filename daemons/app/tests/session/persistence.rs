//! The daemon's database as somebody on the socket meets it: the real process, killed,
//! started again, and with a file that is broken.
use super::{
    socket::Peer,
    support::{DEADLINE, Session},
};
use anyhow::{Context, Result, ensure};
use app_api::stream;
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::time::{sleep, timeout};

const METHOD: &str = "applications.persistence";

async fn category(peer: &mut Peer, id: &str) -> Result<String> {
    let query = json!({"query": id.trim_end_matches(".desktop"), "limit": 1000});
    let reply = peer.call("applications.query", query).await?;
    let applications = &reply["data"]["applications"]["applications"];
    applications
        .as_array()
        .context("applications")?
        .iter()
        .find(|app| app["id"] == id)
        .and_then(|app| app["category"].as_str())
        .map(str::to_owned)
        .context("the application")
}

async fn set_category(peer: &mut Peer, id: &str, category: &str) -> Result<Value> {
    let params = json!({"target_id": id, "category": category});
    peer.call("applications.settings.update", params).await
}

async fn subscribe(peer: &mut Peer, streams: Value) -> Result<()> {
    let request = json!({"op": "subscribe", "streams": streams});
    let reply = peer.request(request).await?;
    ensure!(reply["ok"] == true, "{reply}");
    Ok(())
}

#[tokio::test]
async fn a_damaged_database_is_asked_about_and_answered_over_the_socket() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = Peer::open(&session).await?;
    let stored = set_category(&mut peer, "ok.desktop", "media").await?;
    ensure!(stored["ok"] == true, "{stored}");
    let ready = peer.call(METHOD, json!({})).await?;
    assert_eq!(
        ready["data"]["persistence"],
        json!({"state": "ready", "detail": "", "retrying": false, "question": null, "last_recovery": null})
    );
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

    let mut shell = Peer::open(&session).await?;
    let mut old = Peer::open(&session).await?;
    subscribe(
        &mut shell,
        json!([stream::PERSISTENCE, stream::APPLICATIONS]),
    )
    .await?;
    subscribe(&mut old, json!([stream::APPLICATIONS, stream::CATALOG])).await?;
    let first = shell.event(stream::PERSISTENCE).await?;
    assert_eq!(first["event"], "subscribed");
    // The state follows at once, and again when it changes.
    let question = loop {
        let event = shell.event(stream::PERSISTENCE).await?;
        assert_eq!(event["event"], "changed");
        let now = &event["data"]["persistence"];
        if now["state"] == "broken" {
            break now["question"].clone();
        }
        assert_eq!(now["state"], "without", "{event}");
    };
    assert_eq!(question["problem"], "damaged");
    assert_eq!(question["snapshot_ms"], Value::Null);
    assert_eq!(question["choices"], json!(["start-empty", "try-again"]));

    // The launcher works, and an old caller sees what it always saw without a store.
    assert_eq!(category(&mut old, "ok.desktop").await?, "shell");
    let refused = set_category(&mut old, "ok.desktop", "text").await?;
    assert_eq!(refused["error"]["code"], "validation-error");
    let history = json!({"target_id": "ok.desktop"});
    let history = old.call("applications.history", history).await?;
    assert_eq!(history["ok"], true, "it is in another file: {history}");

    let late = json!({"question": 1, "choice": "start-empty"});
    let late = shell.call("applications.persistence.choose", late).await?;
    assert_eq!(late["error"]["code"], "stale-state");
    let wrong = json!({"question": question["id"], "choice": "wait"});
    let wrong = shell.call("applications.persistence.choose", wrong).await?;
    assert_eq!(wrong["error"]["code"], "validation-error");
    ensure!(fs::read(&database)?.starts_with(b"not a database"));

    let answer = json!({"question": question["id"], "choice": "start-empty"});
    let done = shell
        .call("applications.persistence.choose", answer)
        .await?;
    assert_eq!(done["data"]["persistence"]["state"], "ready", "{done}");
    let kept = done["data"]["persistence"]["last_recovery"]["kept"][0]
        .as_str()
        .context("the old file")?;
    ensure!(fs::read(kept)?.starts_with(b"not a database"));
    loop {
        let event = shell.event(stream::PERSISTENCE).await?;
        if event["data"]["persistence"]["state"] == "ready" {
            break;
        }
    }
    let stored = set_category(&mut old, "ok.desktop", "text").await?;
    ensure!(stored["ok"] == true, "{stored}");
    let heard = old.event(stream::CATALOG).await?;
    assert_eq!(heard["event"], "subscribed");
    drop((shell, old));
    session.shutdown().await
}

/// The daemon is killed while a change of a preference is under way. What it confirmed
/// before is there afterwards, and of the change without an answer all or nothing.
#[tokio::test]
async fn a_daemon_killed_during_a_write_loses_nothing_it_confirmed() -> Result<()> {
    const CATEGORIES: [&str; 4] = ["media", "text", "browser", "code"];
    let mut session = Session::start(true).await?;
    for wait in [0_u64, 1, 2, 3, 5, 8, 13] {
        let mut peer = Peer::open(&session).await?;
        // One change after the other without a pause, until there is no answer.
        let stored = set_category(&mut peer, "ok.desktop", CATEGORIES[0]).await?;
        ensure!(stored["ok"] == true, "{stored}");
        let mut confirmed = 0;
        let changes = async {
            while let Ok(reply) =
                set_category(&mut peer, "ok.desktop", CATEGORIES[(confirmed + 1) % 4]).await
            {
                assert_eq!(reply["ok"], true, "{reply}");
                confirmed += 1;
            }
        };
        let ((), killed) = tokio::join!(changes, async {
            sleep(Duration::from_millis(20 + wait)).await;
            session.crash()
        });
        killed?;
        session.crash_restart().await?;
        let mut peer = Peer::open(&session).await?;
        subscribe(&mut peer, json!([stream::PERSISTENCE])).await?;
        loop {
            let event = peer.event(stream::PERSISTENCE).await?;
            let now = &event["data"]["persistence"];
            assert_ne!(now["state"], "broken", "{event}");
            if now["state"] == "ready" {
                break;
            }
        }
        // The preferences may arrive after the first query.
        let found = timeout(DEADLINE, async {
            loop {
                let category = category(&mut peer, "ok.desktop").await?;
                if category != "shell" {
                    return Result::<_>::Ok(category);
                }
                sleep(Duration::from_millis(20)).await;
            }
        });
        let found = found.await??;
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
    let mut peer = Peer::open(&session).await?;
    let stored = set_category(&mut peer, "ok.desktop", "media").await?;
    ensure!(stored["ok"] == true, "{stored}");
    session.shutdown().await
}

/// The usage history has a file of its own. If that is damaged it begins empty, nobody is
/// asked, and what the person chose stays.
#[tokio::test]
async fn a_damaged_history_begins_empty_and_the_preferences_stay() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = Peer::open(&session).await?;
    let stored = set_category(&mut peer, "ok.desktop", "media").await?;
    ensure!(stored["ok"] == true, "{stored}");
    drop(peer);
    session.shutdown().await?;
    let directory = session.state_path("she3list");
    let history = directory.join("she3list.apphistory.db");
    fs::write(&history, "not a database".repeat(1000))?;
    session.start_after_shutdown().await?;

    let mut shell = Peer::open(&session).await?;
    subscribe(&mut shell, json!([stream::PERSISTENCE])).await?;
    loop {
        let event = shell.event(stream::PERSISTENCE).await?;
        let now = &event["data"]["persistence"];
        assert_eq!(now["question"], Value::Null, "{event}");
        let part = &now["parts"][0];
        if now["state"] == "ready" && part["state"] == "ready" {
            assert_eq!(part["name"], app_api::PERSISTENCE_HISTORY);
            assert_eq!(part["last_recovery"]["kept"], json!([]), "{event}");
            break;
        }
    }
    let params = json!({"target_id": "ok.desktop"});
    let reply = shell.call("applications.history", params).await?;
    assert_eq!(reply["data"]["history"]["points"], json!([]), "{reply}");
    let kept = timeout(DEADLINE, async {
        while category(&mut shell, "ok.desktop").await? != "media" {
            sleep(Duration::from_millis(20)).await;
        }
        Result::<_>::Ok(())
    });
    kept.await??;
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
    let mut peer = Peer::open(&session).await?;
    let stored = set_category(&mut peer, "ok.desktop", "media").await?;
    ensure!(stored["ok"] == true, "{stored}");
    drop(peer);
    session.shutdown().await?;
    for file in &files {
        assert_eq!(fs::read(file)?, b"what the person had before");
    }
    assert_eq!(fs::read_dir(&directory)?.count(), files.len());
    Ok(())
}
