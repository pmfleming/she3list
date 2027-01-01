//! What a wipe does to the clipboard: the whole way from the call to a compositor and back
//! through recording. The process is a child that knows no other compositor than the made-up one.
use crate::{
    Config,
    api::ApiService,
    backend::ClipboardBackend,
    capture::{CaptureControl, Controller},
    history::HistoryBackend,
    settings::SettingsManager,
    wayland_test_server::{Listening, ONLY_ONE, is_the_only_one},
};
use clip_api::{
    Call,
    methods::{GetSettings, HistoryQuery, SetPaused, WipeCommit, WipePrepare},
    params::{PauseParams, QueryParams, WipeParams},
};
use serde_json::json;
use std::{path::Path, process::Command, sync::Arc, time::Duration};

/// Ends a hung test; nothing waits for this long.
const DEADLINE: Duration = Duration::from_secs(30);

/// Everything of the daemon but its bus and its socket.
struct Daemon {
    api: ApiService,
    backend: Arc<HistoryBackend>,
    capture: Arc<Controller>,
}
impl Daemon {
    async fn start(directory: &Path) -> Self {
        let folder = |name: &str| Some(directory.join(name));
        let config = Config {
            runtime_dir: folder("run"),
            history: folder("store/history.db"),
            cache_dir: folder("cache"),
            generated_images: folder("images"),
            ..Config::default()
        };
        let backend = Arc::new(HistoryBackend::open(&config).unwrap());
        let capture = Arc::new(Controller::new(backend.clone()));
        let store = backend.store().unwrap();
        let settings = SettingsManager::with_store(folder("recording"), capture.clone(), store);
        let api = ApiService::with_settings(backend.clone(), settings);
        api.initialize().await;
        Self {
            api,
            backend,
            capture,
        }
    }
    async fn stop(self) {
        self.capture.shutdown().await.unwrap();
        self.backend.shutdown().await.unwrap();
    }
    async fn ask<C: Call>(&self, params: &C::Params) -> C::Result
    where
        C::Params: serde::Serialize,
        C::Result: serde::de::DeserializeOwned,
    {
        let answer = self.api.ask::<C>("a", params).await;
        answer.unwrap_or_else(|error| panic!("{}: {error:?}", C::NAME))
    }
    async fn record(&self) {
        let on = PauseParams {
            paused: false,
            private_mode: false,
        };
        assert!(!self.ask::<SetPaused>(&on).await.capture.paused);
    }
    async fn entries(&self) -> Vec<String> {
        let page = self.ask::<HistoryQuery>(&QueryParams::default()).await;
        let entries = page.history.entries.into_iter();
        entries.map(|it| it.preview.to_string()).collect()
    }
    async fn recorded(&self, expected: &[&str]) {
        until(&format!("{expected:?} recorded"), async || {
            self.entries().await == expected
        })
        .await;
    }
    /// The warning of the answer.
    async fn wipe(&self) -> Option<String> {
        let challenge = self.ask::<WipePrepare>(&json!({})).await;
        let commit = WipeParams {
            challenge_id: challenge.id,
            response: clip_api::WIPE.into(),
        };
        self.ask::<WipeCommit>(&commit).await.result.warning
    }
}

async fn until(what: &str, mut is: impl AsyncFnMut() -> bool) {
    let wait = async {
        while !is().await {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    let waited = tokio::time::timeout(DEADLINE, wait).await;
    waited.unwrap_or_else(|_| panic!("never: {what}"));
}

/// Run `inside` in a process of its own, with a made-up compositor at the path it gets.
fn alone(inside: impl AsyncFnOnce(&Path)) {
    if is_the_only_one() {
        let socket = std::env::var_os(ONLY_ONE).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        return runtime.block_on(inside(Path::new(&socket)));
    }
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().canonicalize().unwrap().join("wayland");
    let test = std::thread::current().name().unwrap().to_owned();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env_clear()
        .env(ONLY_ONE, &socket)
        .env("WAYLAND_DISPLAY", &socket)
        .env("HOME", directory.path())
        .env("XDG_RUNTIME_DIR", directory.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn after_a_wipe_nothing_can_be_pasted_and_nothing_from_before_comes_back() {
    alone(wiped);
}

#[test]
fn what_was_on_the_clipboard_at_a_wipe_is_not_recorded_at_the_next_start() {
    alone(started_again);
}

async fn started_again(socket: &Path) {
    let screen = Listening::on(socket.to_owned());
    let folder = socket.parent().unwrap();
    let daemon = Daemon::start(folder).await;
    daemon.record().await;
    screen.copy(&[("text/plain", b"before the wipe")]);
    daemon.recorded(&["before the wipe"]).await;
    // A kill when the history is wiped, and nothing else yet.
    daemon.capture.set_paused(true, 0).await.unwrap();
    daemon.backend.store().unwrap().wipe().unwrap();
    daemon.stop().await;
    let daemon = Daemon::start(folder).await;
    assert_eq!(screen.pastable(), None);
    assert_eq!(daemon.entries().await, [""; 0]);

    // The next start has nothing more to do, and takes what is there as ever.
    screen.copy(&[("text/plain", b"after it")]);
    daemon.recorded(&["after it"]).await;
    daemon.stop().await;
    let daemon = Daemon::start(folder).await;
    assert!(screen.pastable().is_some());

    // The person was told that it is there still. It does not come back into the history, and
    // what they have copied since is not taken from them.
    screen.state.lock().unwrap().stubborn = true;
    let warning = daemon.wipe().await.unwrap();
    assert!(warning.contains("does not record it again"), "{warning}");
    daemon.stop().await;
    screen.state.lock().unwrap().stubborn = false;
    for _ in 0..2 {
        let daemon = Daemon::start(folder).await;
        // It is ready, so it has seen what is there.
        let settings = daemon.ask::<GetSettings>(&json!({})).await;
        assert_eq!(settings.capture.paused, Some(false));
        assert_eq!(daemon.entries().await, [""; 0]);
        assert!(screen.pastable().is_some());
        daemon.stop().await;
    }
    let daemon = Daemon::start(folder).await;
    screen.copy(&[("text/plain", b"something else")]);
    daemon.recorded(&["something else"]).await;
    let store = daemon.backend.store().unwrap();
    until("the mark is gone", async || {
        store.unfinished().unwrap().is_none()
    })
    .await;
    daemon.stop().await;
}

async fn wiped(socket: &Path) {
    let screen = Listening::on(socket.to_owned());
    let folder = socket.parent().unwrap();
    let daemon = Daemon::start(folder).await;
    daemon.record().await;

    // Another program has the clipboard.
    screen.copy(&[("text/plain", b"of another program")]);
    daemon.recorded(&["of another program"]).await;
    assert_eq!(daemon.wipe().await, None);
    assert_eq!(screen.pastable(), None);
    assert_eq!(daemon.entries().await, [""; 0]);

    // What is copied after it is recorded as ever, and it is not cleared.
    screen.copy(&[("text/plain", b"after the wipe")]);
    daemon.recorded(&["after the wipe"]).await;
    assert!(screen.pastable().is_some());

    // The daemon has the clipboard itself.
    let mine = daemon
        .backend
        .publish("text/plain", b"of the daemon".to_vec(), 1024);
    mine.await.unwrap();
    daemon.recorded(&["of the daemon", "after the wipe"]).await;
    assert_eq!(daemon.wipe().await, None);
    assert_eq!(screen.pastable(), None);

    // Also with what is never recorded, whose bytes the daemon then forgets.
    let secret = daemon.backend.publish_sensitive("made-up secret".into(), 0);
    secret.await.unwrap();
    assert!(screen.pastable().is_some());
    assert_eq!(daemon.wipe().await, None);
    assert_eq!(screen.pastable(), None);
    until("the owner of the secret ends", async || {
        super::secret::OWNERS.load(std::sync::atomic::Ordering::SeqCst) == 0
    })
    .await;

    // At its start the daemon records what is there, so nothing may be there after a wipe.
    screen.copy(&[("text/plain", b"there at the start")]);
    daemon.recorded(&["there at the start"]).await;
    daemon.stop().await;
    let daemon = Daemon::start(folder).await;
    daemon.recorded(&["there at the start"]).await;
    assert_eq!(daemon.wipe().await, None);
    daemon.stop().await;
    let daemon = Daemon::start(folder).await;
    screen.copy(&[("text/plain", b"later")]);
    daemon.recorded(&["later"]).await;

    // A compositor that does not clear it: the history is wiped all the same, and the answer
    // says what is left.
    screen.state.lock().unwrap().stubborn = true;
    let warning = daemon.wipe().await.expect("no word of the clipboard");
    assert!(warning.contains("did not clear the clipboard"), "{warning}");
    assert!(screen.pastable().is_some());
    assert_eq!(daemon.entries().await, [""; 0]);
    daemon.stop().await;
}
