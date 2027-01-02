//! The files that an entry names, the programs that open them, and folders with odd names.
use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::{Path, PathBuf},
    process::Stdio,
};

use anyhow::{Context as _, Result};
use clip_api::{
    MAX_FILES, WIPE,
    clipboard::{Action, Details, PublishFiles, SessionBegin, Thumbnail, WipeCommit, WipePrepare},
    model::{EntryKind, EntrySummary, OperationStatus as Status},
    params::{
        ActionParams, EntryAction, EntryParams, FilePath, FileSelection, FileSelectionOperation,
        ThumbnailParams, WipeParams,
    },
    refusals::NotActed,
};
use futures_util::StreamExt as _;
use shelllist_daemon_core::{
    field_name,
    socket::{Refused, Rule},
};
use tokio::process::{Child, Command};
use url::Url;

use crate::support::{Peer, Session, copied, history, no, png, until};

/// A name that is no text.
const ODD: &[u8] = b"made \xff up";

fn act(entry: &EntrySummary, action: EntryAction) -> ActionParams {
    ActionParams::of(&entry.id, entry.revision, action)
}

/// Each to a line.
fn addresses(paths: &[PathBuf]) -> &'static [u8] {
    let lines = paths.iter().map(|path| {
        let uri = Url::from_file_path(path).unwrap();
        format!("{uri}\r\n")
    });
    lines.collect::<String>().leak().as_bytes()
}

async fn newest(peer: &mut Peer) -> Result<EntrySummary> {
    until("it is recorded", async || {
        Ok(history(peer).await?.entries.into_iter().next())
    })
    .await
}

/// A path is a way through folders. What is before the `..` may be a link to a folder in
/// another place, and then the way back is from there.
#[tokio::test]
async fn a_path_with_two_dots_is_the_file_that_a_program_would_open() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let root = session.root.path().canonicalize()?;
    fs::create_dir_all(root.join("there/deep"))?;
    fs::create_dir(root.join("here"))?;
    std::os::unix::fs::symlink(root.join("there/deep"), root.join("here/link"))?;
    fs::write(root.join("here/file"), "the wrong one")?;
    fs::write(root.join("there/file"), "the right one")?;
    let meant = root.join("here/link/../file");
    assert_eq!(fs::read_to_string(&meant)?, "the right one");
    let files = |path: PathBuf| FileSelection {
        operation: FileSelectionOperation::Copy,
        paths: vec![FilePath::new(path)],
    };
    let published = peer.call::<PublishFiles>(&files(meant)).await?;
    published.map_err(no)?;
    let entry = newest(&mut peer).await?;
    let params = EntryParams {
        entry_id: entry.id,
        revision: None,
    };
    let details = peer.call::<Details>(&params).await?.map_err(no)?;
    let uri = Url::parse(details.files[0].uri.reveal_secret())?;
    assert_eq!(uri.to_file_path().unwrap(), root.join("there/file"));

    // It leads nowhere, so nobody knows which file is meant.
    let nowhere = files(root.join("here/none/../file"));
    let refused = peer.call::<PublishFiles>(&nowhere).await?.map(drop);
    let field = field_name!("paths");
    let rule = Rule::Form;
    assert_eq!(refused, Err(Refused::Invalid { field, rule }));
    assert_eq!(session.screen.published(), 1);
    session.shutdown().await
}

/// The answer has the first hundred, and says how many more there are.
#[tokio::test]
async fn files_that_were_not_sent_are_counted_and_are_not_taken_for_missing() -> Result<()> {
    let (mut session, mut peer) = Session::recording().await?;
    let root = session.root.path().to_owned();
    let paths: Vec<_> = (0..150).map(|it| root.join(format!("{it}"))).collect();
    let entry = copied(&session, &mut peer, "text/uri-list", addresses(&paths)).await?;
    let params = EntryParams {
        entry_id: entry.id.clone(),
        revision: None,
    };
    let details = peer.call::<Details>(&params).await?.map_err(no)?;
    assert_eq!(details.files.len(), MAX_FILES);
    assert_eq!(details.files_left_out, 50);
    let mut open = async |index| {
        let params = ActionParams {
            file_index: Some(index),
            ..act(&entry, EntryAction::OpenFile)
        };
        anyhow::Ok(peer.call::<Action>(&params).await?.map(drop))
    };
    let gone = Err(Refused::Said(NotActed::FileGone));
    assert_eq!(open(99).await?, gone);
    for index in [100, 149] {
        let left_out = Err(Refused::Said(NotActed::FileLeftOut));
        assert_eq!(open(index).await?, left_out, "{index}");
    }
    let none = Refused::Invalid {
        field: field_name!("file_index"),
        rule: Rule::Range {
            least: 0,
            most: 149,
        },
    };
    assert_eq!(open(150).await?, Err(none));
    session.shutdown().await
}

/// Only the database has to be in a folder whose name is a text: its engine asks for one.
#[tokio::test]
async fn the_folders_of_the_daemon_have_any_name_there_is() -> Result<()> {
    let mut home = PathBuf::new();
    let mut session = Session::start_with(|root, command| {
        home = root.join(OsStr::from_bytes(ODD));
        fs::create_dir(&home).unwrap();
        for (variable, folder) in [
            ("HOME", ""),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_STATE_HOME", "state"),
        ] {
            command.env(variable, home.join(folder));
        }
    })
    .await?;
    let mut peer = session.peer().await?;
    crate::support::record(&mut peer).await?;
    let image = copied(&session, &mut peer, "image/png", png().leak()).await?;
    let params = ThumbnailParams {
        entry_id: image.id.clone(),
        revision: None,
        edge: None,
    };
    let thumbnail = peer.call::<Thumbnail>(&params).await?.map_err(no)?;
    let thumbnail = thumbnail.path.reveal_secret().to_owned();
    assert!(thumbnail.starts_with(&home), "{thumbnail:?}");
    image::open(&thumbnail)?;

    let window = peer.call::<SessionBegin>(&()).await?.map_err(no)?;
    let link = ActionParams {
        session_id: Some(window.id),
        ..act(&image, EntryAction::ImageAsFile)
    };
    let linked = peer.call::<Action>(&link).await?.map_err(no)?;
    let picture = linked.path.context("no file")?.reveal_secret().to_owned();
    assert!(picture.starts_with(&home) && picture.exists());
    // It is known as the picture of that entry, and not taken for something else that was
    // copied.
    until("it is recorded", async || {
        let now = history(&mut peer).await?;
        Ok((now.entries.iter().all(|it| it.id == image.id) && now.current.is_some()).then_some(()))
    })
    .await?;
    let prepared = peer.call::<WipePrepare>(&()).await?.map_err(no)?;
    let wipe = WipeParams {
        challenge_id: prepared.id,
        response: WIPE.into(),
    };
    let wiped = peer.call::<WipeCommit>(&wipe).await?.map_err(no)?;
    assert_eq!(wiped.warning, None);
    assert!(!picture.exists() && !thumbnail.exists());
    session.shutdown().await
}

/// A bus of the test's own, with a file manager that tells what it is asked to show.
struct FileManager {
    bus: Child,
    connection: zbus::Connection,
}

impl FileManager {
    fn address(root: &Path) -> String {
        format!("unix:path={}", root.join("bus").display())
    }

    async fn start(root: &Path) -> Result<Self> {
        let config = root.join("bus.conf");
        let address = Self::address(root);
        let text = format!(
            "<busconfig><type>session</type><listen>{address}</listen><policy context=\"default\">\
             <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/>\
             </policy></busconfig>"
        );
        fs::write(&config, text)?;
        let bus = Command::new("dbus-daemon")
            .arg("--nofork")
            .arg("--config-file")
            .arg(config)
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let connection = until("there is a bus", async || {
            let builder = zbus::connection::Builder::address(address.as_str());
            Ok(builder.build().await.ok())
        })
        .await?;
        connection
            .request_name("org.freedesktop.FileManager1")
            .await?;
        Ok(Self { bus, connection })
    }

    /// What it is asked to show next.
    async fn shows(&self) -> Result<Vec<String>> {
        let mut messages = zbus::MessageStream::from(&self.connection);
        while let Some(message) = messages.next().await {
            let message = message?;
            let header = message.header();
            if header.member().is_some_and(|it| *it == "ShowItems") {
                let (addresses, _): (Vec<String>, String) = message.body().deserialize()?;
                self.connection.reply(&header, &()).await?;
                return Ok(addresses);
            }
        }
        anyhow::bail!("the bus is gone")
    }
}

#[tokio::test]
async fn addresses_and_files_are_opened_and_shown() -> Result<()> {
    let mut manager = None;
    let mut session = Session::start_with(|root, command| {
        command.env("DBUS_SESSION_BUS_ADDRESS", FileManager::address(root));
        manager = Some(root.to_owned());
    })
    .await?;
    let mut manager = FileManager::start(&manager.unwrap()).await?;
    let mut peer = session.peer().await?;
    crate::support::record(&mut peer).await?;

    let address = b"https://example.test/made?up=1";
    let link = copied(&session, &mut peer, "text/plain", address).await?;
    assert_eq!(link.kind, EntryKind::Link);
    let first = act(&link, EntryAction::OpenUrl);
    let opened = peer.call::<Action>(&first).await?.map_err(no)?;
    assert_eq!(opened.status, Status::Completed);

    let folder = session.root.path().canonicalize()?;
    let odd = folder.join(OsStr::from_bytes(ODD));
    fs::write(&odd, "made up")?;
    let paths = [folder.join("bin"), odd.clone()];
    let files = copied(&session, &mut peer, "text/uri-list", addresses(&paths)).await?;
    let second = |action| ActionParams {
        file_index: Some(1),
        ..act(&files, action)
    };
    let open = second(EntryAction::OpenFile);
    let opened = peer.call::<Action>(&open).await?.map_err(no)?;
    assert_eq!(opened.status, Status::Completed);
    let wanted = [
        b"open ",
        &address[..],
        b"\nopen ",
        odd.as_os_str().as_bytes(),
        b"\n",
    ]
    .concat();
    until("both are opened", async || {
        let effects = fs::read(session.root.path().join("effects")).unwrap_or_default();
        Ok((effects.len() >= wanted.len()).then_some(effects))
    })
    .await
    .map(|effects| assert_eq!(effects, wanted, "{:?}", String::from_utf8_lossy(&effects)))?;

    let second = second(EntryAction::RevealFile);
    let (shown, answer) = tokio::join!(manager.shows(), peer.call::<Action>(&second));
    assert_eq!(answer?.map_err(no)?.status, Status::Completed);
    let shown: Vec<_> = shown?
        .iter()
        .map(|it| Url::parse(it).unwrap().to_file_path().unwrap())
        .map(|it| it.into_os_string().into_vec())
        .collect();
    assert_eq!(shown, [odd.into_os_string().into_vec()]);
    manager.bus.kill().await?;
    session.shutdown().await
}

/// A setting that cannot be followed is no reason to have no editor.
#[tokio::test]
async fn without_a_good_setting_pictures_go_to_satty() -> Result<()> {
    let mut session = Session::start_with(|root, command| {
        let log = fs::File::create(root.join("log")).unwrap();
        command.env("RUST_LOG", "warn").stderr(log).env(
            "CLIP_DAEMON_IMAGE_EDITOR_COMMAND",
            "editor\n\n{input}\n{output}",
        );
    })
    .await?;
    let mut peer = session.peer().await?;
    crate::support::record(&mut peer).await?;
    let image = copied(&session, &mut peer, "image/png", png().leak()).await?;
    let annotate = act(&image, EntryAction::Annotate);
    let mut asked = peer.ask::<Action>(&annotate).await?;
    asked.answer().await?.map_err(no)?;
    let last = asked.then().until(|it| it.status.is_over()).await?;
    assert_eq!(last.status, Status::Completed);
    assert_eq!(session.effects(), ["satty"]);
    let log = fs::read_to_string(session.root.path().join("log"))?;
    let warned = log.lines().find(|it| it.contains("invalid image editor"));
    let warned = warned.with_context(|| format!("no warning: {log}"))?;
    assert!(
        warned.contains("WARN") && warned.contains("line 2 is empty"),
        "{log}"
    );
    session.shutdown().await
}
