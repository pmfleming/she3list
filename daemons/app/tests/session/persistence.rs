//! The daemon's database as somebody on the socket meets it: the real process, killed,
//! started again, and with a file that is broken.
use super::{socket::Peer, support::Session};
use anyhow::{Context, Result, ensure};
use app_api::stream;
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::time::sleep;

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
    assert_eq!(history["error"]["code"], "daemon-unavailable");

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

/// A thousand programs appear, and the daemon is killed at some moment while it stores
/// the large catalog. What was acknowledged before is there afterwards.
#[tokio::test]
async fn a_daemon_killed_during_a_large_write_loses_nothing_it_confirmed() -> Result<()> {
    const PROGRAMS: usize = 3000;
    let mut session = Session::start(true).await?;
    let entries = session.root.path().join("data/applications");
    let long = "x".repeat(700);
    for (round, wait) in [0_u64, 15, 40, 90].into_iter().enumerate() {
        let chosen = ["media", "text", "browser", "code"][round];
        let mut peer = Peer::open(&session).await?;
        let stored = set_category(&mut peer, "ok.desktop", chosen).await?;
        ensure!(stored["ok"] == true, "{stored}");
        for index in 0..PROGRAMS {
            fs::write(
                entries.join(format!("many-{index}.desktop")),
                format!(
                    "[Desktop Entry]\nType=Application\nName={round} {index} {long}\nExec=true\n"
                ),
            )?;
        }
        let refresh = json!({"query": "ok", "limit": 1});
        let reply = peer.call("applications.refresh", refresh).await?;
        ensure!(reply["ok"] == true, "{reply}");
        sleep(Duration::from_millis(wait)).await;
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
        while category(&mut peer, "ok.desktop").await? != chosen {
            sleep(Duration::from_millis(20)).await;
        }
    }
    session.shutdown().await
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
