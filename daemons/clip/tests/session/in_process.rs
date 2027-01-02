//! The daemon as a library call: no binary, no signal. The test runs itself again as a
//! child with nothing of the host in its environment, because the compositor is found through
//! the environment, which belongs to the whole process. The folders are its own; there is no
//! compositor, and capture is paused.
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Result, bail, ensure};
use clip_api::{
    ClipDaemon, WIPE,
    clipboard::{
        Details, GetSettings, HistoryChanged, HistoryQuery, HistoryRevision, HistorySearch,
        SetPaused, UpdateSettings, WipeCommit, WipePrepare,
    },
    model::HistoryState,
    params::{EntryParams, PauseParams, QueryParams, SearchParams, SettingsUpdate, WipeParams},
    refusals::{NoEntry, NoHistory, NoPage, NotSwitched, NotUpdated, NotWiped},
};
use clip_daemon::{
    Config,
    history_store::{HistoryStore, StorePolicy},
};
use shelllist_daemon_core::socket::Refused;
use tokio::{
    sync::oneshot,
    task::JoinHandle,
    time::{Duration, sleep, timeout},
};

use crate::support::{Peer, no};

const INSIDE: &str = "CLIP_DAEMON_TEST_IN_PROCESS";
/// Ends a hung test; nothing waits for this long.
const DEADLINE: Duration = Duration::from_secs(60);

#[test]
fn the_library_runs_and_stops_without_the_binary() {
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        return runtime.block_on(async {
            let done = timeout(DEADLINE, start_ask_stop()).await;
            done.expect("hung").unwrap();
        });
    }
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().canonicalize().unwrap().join("run");
    fs::DirBuilder::new().mode(0o700).create(&runtime).unwrap();
    let test = std::thread::current().name().unwrap().to_owned();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env_clear()
        .env(INSIDE, "1")
        .env("HOME", root.path())
        .env("XDG_RUNTIME_DIR", runtime)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Running {
    stop: oneshot::Sender<()>,
    daemon: JoinHandle<Result<()>>,
    peer: Peer,
}

impl Running {
    async fn start(config: &Config, socket: &Path) -> Result<Self> {
        let (stop, stopped) = oneshot::channel();
        let daemon = tokio::spawn(clip_daemon::run(config.clone(), async {
            let _ = stopped.await;
        }));
        let peer = loop {
            match Peer::open(ClipDaemon, socket).await {
                Ok(peer) => break peer,
                Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(10)).await,
                Err(_) => bail!("the daemon ended: {:?}", daemon.await),
            }
        };
        Ok(Self { stop, daemon, peer })
    }

    async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.daemon.await?
    }
}

async fn start_ask_stop() -> Result<()> {
    let config = Config::from_environment();
    let socket = config.runtime_dir.as_deref().unwrap();
    let socket = socket.join("clip-daemon.sock");
    let database = config.history.clone().unwrap();
    ensure!(!database.exists(), "not a fresh folder: {database:?}");
    remember(&database, "Something from before");

    // Twice: the second one needs all that the first one held.
    for _ in 0..2 {
        let mut running = Running::start(&config, &socket).await?;
        let settings = running.peer.call::<GetSettings>(&()).await?.map_err(no)?;
        assert_eq!(settings.capture.paused, Some(true));
        assert_eq!(settings.history.unwrap().max_entries, 1000);
        let page = QueryParams::default();
        let page = running
            .peer
            .call::<HistoryQuery>(&page)
            .await?
            .map_err(no)?;
        assert_eq!(page.total, 1);
        assert_eq!(page.entries[0].preview, "Something from before");
        running.stop().await?;
        ensure!(!socket.exists(), "the socket is still there");
    }

    // A stop from before the start is not lost.
    clip_daemon::run(config.clone(), std::future::ready(())).await?;
    HistoryStore::open(&database)?.shutdown()?;

    // A damaged history is the person's to decide about: the daemon runs without, says so,
    // and touches nothing, however often it starts.
    let whole = fs::read(&database)?;
    let folder = database.parent().unwrap();
    let content = folder.join("history.db-contents");
    fs::write(content.join("0".repeat(32)), "made-up content")?;
    for damaged in [
        Some(b"no history at all".as_slice()),
        Some(&whole[..9000]),
        None,
    ] {
        match damaged {
            Some(bytes) => fs::write(&database, bytes)?,
            None => fs::remove_file(&database)?,
        }
        let before = files(folder)?;
        for _ in 0..2 {
            let mut running = Running::start(&config, &socket).await?;
            without_a_history(&mut running.peer, &config).await?;
            running.stop().await?;
            assert_eq!(files(folder)?, before);
        }
    }
    Ok(())
}

/// Whatever needs the history says in a word why there is none, and the settings say more.
async fn without_a_history(peer: &mut Peer, config: &Config) -> Result<()> {
    const DAMAGED: NoHistory = NoHistory::Damaged;
    let health = peer.call::<GetSettings>(&()).await?.map_err(no)?;
    let error = health.error.unwrap();
    assert!(error.contains("history is damaged"), "{error}");
    assert!(health.history.is_none());
    let no_page = Err(Refused::Said(NoPage::History(DAMAGED)));
    let page = peer.call::<HistoryQuery>(&QueryParams::default()).await?;
    assert_eq!(page, no_page);
    let page = peer.call::<HistorySearch>(&SearchParams::default()).await?;
    assert_eq!(page, Err(Refused::Said(NoPage::History(DAMAGED))));
    let entry = EntryParams {
        entry_id: "made up".into(),
        revision: None,
    };
    let details = peer.call::<Details>(&entry).await?.map(drop);
    assert_eq!(details, Err(Refused::Said(NoEntry::History(DAMAGED))));
    let revision = peer.call::<HistoryRevision>(&()).await?;
    assert_eq!(revision, Err(Refused::Said(DAMAGED)));
    let mut states = peer.watch::<HistoryChanged>(&()).await?;
    assert_eq!(states.state().await?, HistoryState::Unreadable(DAMAGED));
    peer.stop(states).await?;

    // Not even if the person wants to record, or to wipe.
    let saved = || fs::read(config.recording.as_ref().unwrap()).ok();
    let recording = saved();
    let resume = PauseParams {
        paused: false,
        private_mode: false,
    };
    let refused = peer.call::<SetPaused>(&resume).await?;
    assert_eq!(refused, Err(Refused::Said(NotSwitched::History(DAMAGED))));
    let limits = SettingsUpdate {
        max_entries: Some(7),
        ..SettingsUpdate::default()
    };
    let refused = peer.call::<UpdateSettings>(&limits).await?;
    assert_eq!(refused, Err(Refused::Said(NotUpdated::History(DAMAGED))));
    // A call that is refused has saved nothing.
    assert_eq!(saved(), recording);
    let wipe = WipeParams {
        challenge_id: peer.call::<WipePrepare>(&()).await?.map_err(no)?.id,
        response: WIPE.into(),
    };
    let refused = peer.call::<WipeCommit>(&wipe).await?;
    assert_eq!(refused, Err(Refused::Said(NotWiped::History(DAMAGED))));
    Ok(())
}

/// Every file of the history, with its content.
fn files(folder: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut all = BTreeMap::new();
    for file in fs::read_dir(folder)? {
        let path = file?.path();
        if path.is_dir() {
            all.extend(files(&path)?);
        } else {
            all.insert(path.clone(), fs::read(path)?);
        }
    }
    Ok(all)
}

fn remember(database: &Path, text: &str) {
    let store = HistoryStore::open(database).unwrap();
    store
        .apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
    store.insert("text/plain", text.as_bytes()).unwrap();
    store.shutdown().unwrap();
}
