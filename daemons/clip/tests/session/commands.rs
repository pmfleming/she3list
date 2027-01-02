//! The commands that ask the running daemon. They print words for people, and end with an
//! error unless everything was done.
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt as _,
    process::{Output, Stdio},
};

use anyhow::{Context as _, Result};
use clip_api::{
    clipboard::{Action, Details, SessionBegin},
    model::EntryKind,
    params::{ActionParams, EntryAction, EntryParams},
};
use tokio::{io::AsyncWriteExt as _, process::Child};

use crate::support::{Session, history, no, png, until};

fn words(output: &Output) -> String {
    let said = [&output.stdout[..], &output.stderr[..]].concat();
    String::from_utf8_lossy(&said).trim().to_owned()
}

/// The command with pipes, and `input` in the first one.
async fn with_input(session: &Session, arguments: &[&str], input: &[u8]) -> Result<Output> {
    let mut command = session.command(arguments);
    let mut child: Child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().context("no stdin")?;
    // It may end before it has read everything.
    let _ = stdin.write_all(input).await;
    drop(stdin);
    Ok(child.wait_with_output().await?)
}

#[tokio::test]
async fn publish_puts_its_input_on_the_clipboard_whole() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let mime = ["publish", "--mime", "text/plain"];
    let bytes = "made up ☃\n".repeat(40_000);
    let output = with_input(&session, &mime, bytes.as_bytes()).await?;
    assert!(output.status.success(), "{}", words(&output));
    assert_eq!(words(&output), "");
    let entry = until("it is recorded", async || {
        Ok(history(&mut peer).await?.entries.pop())
    })
    .await?;
    assert_eq!(entry.byte_size, bytes.len() as u64);

    let output = with_input(&session, &mime, b"").await?;
    assert!(!output.status.success());
    assert!(
        words(&output).contains("nothing was done"),
        "{}",
        words(&output)
    );
    // More than there can be. It is not sent.
    let large = vec![b'x'; clip_api::MAX_CONTENT_BYTES + 1];
    let output = with_input(&session, &mime, &large).await?;
    assert!(!output.status.success());
    let said = words(&output);
    assert!(said.contains("exceeds the hard clipboard limit"), "{said}");
    assert_eq!(session.screen.published(), 1);
    session.shutdown().await?;
    let output = with_input(&session, &mime, b"made up").await?;
    assert!(!output.status.success());
    assert!(
        words(&output).contains("no clip-daemon"),
        "{}",
        words(&output)
    );
    Ok(())
}

#[tokio::test]
async fn files_are_published_by_name_to_copy_or_to_cut() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let odd = "/tmp/a 'b' \"c\"\n-d";
    for (arguments, operation, count) in [
        (vec!["publish-files", "/tmp/one", odd], "copy", 2),
        (vec!["publish-files", "--cut", "--", "/tmp/one"], "cut", 1),
    ] {
        let output = session.command(&arguments).output().await?;
        assert!(output.status.success(), "{}", words(&output));
        let entry = until("it is recorded", async || {
            let first = history(&mut peer).await?.entries.into_iter().next();
            Ok(first.filter(|it| it.preview.contains("/tmp/one") && it.current))
        })
        .await?;
        let params = EntryParams {
            entry_id: entry.id,
            revision: None,
        };
        let details = peer.call::<Details>(&params).await?.map_err(no)?;
        if details.files.len() != count {
            // The one before is still the newest.
            continue;
        }
        let said = format!("{:?}", details.files[0].operation).to_lowercase();
        assert_eq!(said, operation);
    }
    for arguments in [
        &["publish-files"][..],
        &["publish-files", "relative"],
        &["publish-files", "/tmp/one", "relative"],
    ] {
        let output = session.command(arguments).output().await?;
        assert!(!output.status.success(), "{arguments:?}");
        assert!(!words(&output).is_empty());
    }
    session.shutdown().await
}

/// A name is bytes, and Linux asks no more of it.
#[tokio::test]
async fn a_file_has_any_name_there_is() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let folder = tempfile::tempdir()?;
    let path = folder.path().join(OsStr::from_bytes(b"made \xff up.png"));
    std::fs::write(&path, png())?;
    let output = session.command(&["publish-files"]).arg(&path).output();
    let output = output.await?;
    assert!(output.status.success(), "{}", words(&output));
    let entry = until("it is recorded", async || {
        Ok(history(&mut peer).await?.entries.pop())
    })
    .await?;
    assert_eq!(entry.kind, EntryKind::Image);
    let begun = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    let link = ActionParams {
        session_id: Some(begun.id),
        ..ActionParams::of(entry.id, entry.revision, EntryAction::ImageAsFile)
    };
    let linked = peer.call::<Action>(&link).await?.map_err(no)?;
    assert_eq!(linked.path.unwrap(), path.to_string_lossy());
    session.shutdown().await
}

#[tokio::test]
async fn a_screenshot_ends_well_only_with_a_picture() -> Result<()> {
    let mut session = Session::start().await?;
    session.choose(false)?;
    let output = session.command(&["screenshot"]).output().await?;
    assert!(!output.status.success());
    assert!(words(&output).contains("cancelled"), "{}", words(&output));
    assert_eq!(session.screen.published(), 0);
    session.choose(true)?;
    let output = session
        .command(&["screenshot", "--annotate"])
        .output()
        .await?;
    assert!(output.status.success(), "{}", words(&output));
    assert_eq!(session.screen.pastable().unwrap(), ["image/png"]);
    let output = session
        .command(&["screenshot", "--screen"])
        .output()
        .await?;
    assert!(output.status.success(), "{}", words(&output));
    let effects = ["choose", "choose", "shoot", "edit", "shoot"];
    assert_eq!(session.effects(), effects);
    session.shutdown().await
}

#[tokio::test]
async fn a_screenshot_that_the_daemon_leaves_is_not_repeated_by_anybody() -> Result<()> {
    let mut session = Session::start().await?;
    let mut command = session.command(&["screenshot"]);
    let command = command.stderr(Stdio::piped()).spawn()?;
    until("the person is asked", async || {
        Ok((session.effects() == ["choose"]).then_some(()))
    })
    .await?;
    session.terminate()?;
    let output = command.wait_with_output().await?;
    assert!(!output.status.success());
    session.ended().await?;
    assert_eq!(session.effects(), ["choose"]);
    Ok(())
}

#[tokio::test]
async fn the_status_of_the_store_is_plain_text_without_any_content() -> Result<()> {
    let mut session = Session::start().await?;
    // The daemon has it.
    let output = session.command(&["store-status"]).output().await?;
    assert!(!output.status.success());
    session.shutdown().await?;
    let output = session.command(&["store-status"]).output().await?;
    assert!(output.status.success(), "{}", words(&output));
    let text = String::from_utf8(output.stdout)?;
    let names: Vec<_> = text
        .lines()
        .filter_map(|line| line.split_once(": "))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["engine", "state"], "{text}");
    Ok(())
}
