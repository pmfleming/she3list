//! The exact text of the daemon's messages, as they come off its own socket and bus.
//!
//! The contract tests compare JSON values, which does not show the order of the keys or
//! how numbers are written. This one drives a real service in a process of its own, with
//! a private bus, home folder and `hyprctl`, and compares every line with
//! `test_support/wire-v2.txt`: a name, a tab and the text. Only what differs from run to
//! run is replaced, see [`steady`].
//!
//! `CLIP_WIRE_RECORD=<file>` writes what was sent instead of comparing it.
use super::*;
use crate::{
    backend::*,
    capture::CaptureControl,
    daemon::subscription::HistoryUpdate,
    history_store::{HistoryStore, StorePolicy},
    model::*,
    settings::SettingsManager,
};
use futures_util::StreamExt;
use serde_json::value::RawValue;
use shelllist_daemon_core::ServerMessage;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};

const FROZEN: &str = clip_api::fixtures::FROZEN_TEXT;
const THIS_TEST: &str =
    "daemon::socket::tests::wire_text::every_message_keeps_its_exact_text_on_the_socket";
/// Above 2^53, where a number that went through JavaScript or a float would change.
const LARGE: u64 = (1 << 53) + 1;
const QUOTING: &str = "\"é\" 🦀\n\t\\ \u{1} </x>";

/// Answers every method. Asynchronous work ends when the test says so.
struct Backend {
    fake: FakeBackend,
    operations: Mutex<HashMap<String, OperationResult>>,
    events: tokio::sync::broadcast::Sender<OperationResult>,
    offline: AtomicBool,
}
impl Backend {
    fn new(entries: Vec<EntryDetails>) -> Arc<Self> {
        Arc::new(Self {
            fake: FakeBackend::with_entries(entries),
            operations: Mutex::default(),
            events: tokio::sync::broadcast::channel(64).0,
            offline: AtomicBool::new(false),
        })
    }
    fn start(&self, action: &str, message: &str) -> OperationResult {
        let mut operation = crate::model::completed(action, message);
        operation.status = "started".into();
        self.settle(operation.clone());
        operation
    }
    fn settle(&self, operation: OperationResult) {
        self.operations
            .lock()
            .unwrap()
            .insert(operation.id.clone(), operation.clone());
        let _ = self.events.send(operation);
    }
    fn finish(&self, id: &str, status: &str, message: &str, path: Option<&str>, warning: bool) {
        let mut operation = self.operations.lock().unwrap()[id].clone();
        operation.status = status.into();
        operation.message = message.into();
        operation.path = path.map(str::to_owned);
        operation.warning = warning.then(|| "Saved, but not copied".into());
        self.settle(operation);
    }
    fn online(&self) -> BackendResult<()> {
        if self.offline.load(SeqCst) {
            return Err(BackendError::unavailable("History store is unavailable"));
        }
        Ok(())
    }
}
#[async_trait::async_trait]
impl ClipboardBackend for Backend {
    fn operation_events(&self) -> tokio::sync::broadcast::Receiver<OperationResult> {
        self.events.subscribe()
    }
    fn active_operations(&self) -> BackendResult<HashSet<String>> {
        let operations = self.operations.lock().unwrap();
        Ok(operations
            .values()
            .filter(|operation| operation.status == "started")
            .map(|operation| operation.id.clone())
            .collect())
    }
    fn operation_status(&self, id: &str) -> BackendResult<Option<OperationResult>> {
        Ok(self.operations.lock().unwrap().get(id).cloned())
    }
    async fn status(&self) -> BackendStatus {
        self.fake.status().await
    }
    async fn change_token(&self) -> BackendResult<u64> {
        self.online()?;
        self.fake.change_token().await
    }
    async fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        self.online()?;
        self.fake.query(query).await
    }
    async fn revision(&self, id: &str) -> BackendResult<u64> {
        self.fake.revision(id).await
    }
    async fn details(&self, id: &str, max: usize) -> BackendResult<EntryDetails> {
        self.fake.details(id, max).await
    }
    async fn thumbnail(
        &self,
        id: &str,
        revision: Option<u64>,
        edge: u32,
    ) -> BackendResult<EntryThumbnail> {
        let actual = self.fake.revision(id).await?;
        if revision.is_some_and(|revision| revision != actual) {
            return Err(BackendError::stale("Clipboard entry revision is stale"));
        }
        Ok(EntryThumbnail {
            entry_id: id.into(),
            revision: actual,
            path: format!("/private/cache/clip-daemon/thumbnails/{id}-{actual}-{edge}.png"),
            width: edge,
            height: edge / 2,
        })
    }
    async fn capture_screenshot(
        &self,
        region: ScreenshotRegion,
        max: u64,
    ) -> BackendResult<OperationResult> {
        self.fake.capture_screenshot(region, max).await
    }
    async fn interactive_screenshot(
        &self,
        _: InteractiveScreenshot,
        _: u64,
    ) -> BackendResult<OperationResult> {
        Ok(self.start("screenshot", "Select an area"))
    }
    async fn publish(
        &self,
        mime: &str,
        bytes: Vec<u8>,
        max: u64,
    ) -> BackendResult<OperationResult> {
        self.fake.publish(mime, bytes, max).await
    }
    async fn publish_sensitive(&self, _: String, _: u16) -> BackendResult<OperationResult> {
        Ok(crate::model::completed(
            "publish-sensitive",
            "Sensitive text copied",
        ))
    }
    async fn publish_files(
        &self,
        selection: FileSelection,
        max: u64,
    ) -> BackendResult<OperationResult> {
        self.fake.publish_files(selection, max).await
    }
    async fn mutate(
        &self,
        id: &str,
        revision: Option<u64>,
        mutation: BackendMutation,
    ) -> BackendResult<OperationResult> {
        if matches!(mutation, BackendMutation::Cleanup) {
            return Err(operation_error("Caches could not be removed"));
        }
        let mut operation = self.fake.mutate(id, revision, mutation).await?;
        match mutation {
            BackendMutation::Annotate { .. } => {
                return Ok(self.start("annotate", "Image editor opened"));
            }
            BackendMutation::ImageAsFile { .. } => {
                operation.path = Some("/private/Pictures/clipboard-image.png".into());
            }
            _ => {}
        }
        Ok(operation)
    }
    async fn remove_many(&self, targets: &[EntryTarget]) -> BackendResult<OperationResult> {
        self.fake.remove_many(targets).await
    }
    async fn replace(
        &self,
        id: &str,
        revision: u64,
        mime: &str,
        bytes: &[u8],
    ) -> BackendResult<ReplacementResult> {
        let mut result = self.fake.replace(id, revision, mime, bytes).await?;
        if bytes == b"unpublished" {
            result.selection_published = false;
            result.publication_message = "Text saved, but it could not be copied".into();
        }
        Ok(result)
    }
    async fn cancel_operation(&self, id: &str) -> BackendResult<bool> {
        self.finish(id, "cancelled", "Image operation cancelled", None, false);
        Ok(true)
    }
}

/// Verified capture that has lost one entry.
struct Dropping;
#[async_trait::async_trait]
impl CaptureControl for Dropping {
    async fn set_paused(&self, _: bool, _: u64) -> Result<(), String> {
        Ok(())
    }
    async fn is_paused(&self) -> Result<bool, String> {
        Ok(true)
    }
    fn last_dropped(&self) -> Option<String> {
        Some("Clipboard capture was not stored: queue full".into())
    }
}

fn details(id: &str, kind: EntryKind, text: Option<&str>) -> EntryDetails {
    let mut details = entry();
    details.entry.id = id.into();
    details.entry.kind = kind;
    details.entry.preview = text.unwrap_or("binary").into();
    details.text = text.map(str::to_owned);
    details
}
fn entries() -> Vec<EntryDetails> {
    let mut quoting = details("quoting", EntryKind::Text, Some(QUOTING));
    quoting.entry.revision = LARGE;
    quoting.entry.byte_size = LARGE;
    quoting.entry.favorite = true;
    quoting.entry.current = true;
    let mut image = details("image", EntryKind::Image, None);
    image.entry.mime = "image/png".into();
    image.image = Some(ImageMetadata {
        width: 1920,
        height: 1080,
    });
    let mut files = details("files", EntryKind::Files, Some("file:///private/one.txt"));
    files.entry.mime = "x-special/gnome-copied-files".into();
    files.files = vec![FilePreview {
        display_name: "one.txt".into(),
        uri: "file:///private/one.txt".into(),
        exists: false,
        operation: "copy".into(),
    }];
    let mut long = details("long", EntryKind::Text, Some("the start"));
    long.preview_truncated = true;
    vec![
        entry(),
        quoting,
        image,
        files,
        long,
        details("link", EntryKind::Link, Some("not a link")),
        details("html", EntryKind::Html, Some("<b>bold</b>")),
        details("json", EntryKind::Json, Some("{}")),
        details("color", EntryKind::Color, Some("#aabbcc")),
        details("binary", EntryKind::Binary, None),
    ]
}

/// Replaces what is random: identities by their place in the message, and the second in
/// which a cursor expires.
fn steady(text: &str) -> String {
    fn run(text: &str, count: usize) -> Option<&str> {
        text.get(..count)
            .filter(|it| it.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }
    fn identity(text: &str) -> Option<&str> {
        let mut at = 0;
        for count in [8, 4, 4, 4, 12] {
            run(&text[at..], count)?;
            at += count;
            if count != 12 {
                text[at..].starts_with('-').then_some(())?;
                at += 1;
            }
        }
        text.get(..at)
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut result = String::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(found) = identity(rest).or_else(|| run(rest, 32)) {
            let place = seen.iter().position(|it| *it == found).unwrap_or_else(|| {
                seen.push(found);
                seen.len() - 1
            }) + 1;
            result += &if found.len() == 32 {
                format!("{place:032}")
            } else {
                format!("00000000-0000-4000-8000-{place:012}")
            };
            at += found.len();
        } else if rest.starts_with("\\\"expires\\\":") {
            result += "\\\"expires\\\":120";
            at += rest.find(',').unwrap();
        } else {
            let next = rest.chars().next().unwrap();
            result.push(next);
            at += next.len_utf8();
        }
    }
    result
}

struct Recorder {
    peer: Peer,
    waiting: VecDeque<(String, Box<RawValue>)>,
    sent: Vec<(String, String)>,
}
impl Recorder {
    async fn new(fixture: &Fixture) -> Self {
        Self {
            peer: fixture.peer().await,
            waiting: VecDeque::new(),
            sent: Vec::new(),
        }
    }
    async fn line(&mut self, name: &str) -> ServerMessage {
        let mut line = String::new();
        let read = timeout(DEADLINE, self.peer.read_line(&mut line)).await;
        let read = read.unwrap_or_else(|_| panic!("{name} never came"));
        assert!(read.unwrap() > 0, "{name}: the daemon hung up");
        ServerMessage::parse(&line).unwrap()
    }
    fn keep(&mut self, name: &str, text: &str) -> Value {
        self.sent.push((name.into(), steady(text)));
        serde_json::from_str(text).unwrap()
    }
    async fn send(&mut self, name: &str, request: Value) -> Value {
        self.peer
            .get_mut()
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        loop {
            match self.line(name).await {
                ServerMessage::Response { result, .. } => {
                    return self.keep(name, result.unwrap().get());
                }
                ServerMessage::Event { stream, event, .. } => {
                    self.waiting.push_back((stream, event));
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }
    /// `name` is a method, and what is special about this call of it.
    async fn call(&mut self, name: &str, params: Value) -> Value {
        let method = name.split(' ').next().unwrap();
        let reply = self
            .send(
                &format!("reply {name}"),
                json!({"op":"call", "id":"call", "method":method, "params":params}),
            )
            .await;
        assert_eq!(reply["ok"], true, "{name}: {reply}");
        reply["data"].clone()
    }
    async fn refused(&mut self, name: &str, code: &str, params: Value) {
        let method = name.split(' ').next().unwrap();
        let reply = self
            .send(
                &format!("error {name}"),
                json!({"op":"call", "id":"call", "method":method, "params":params}),
            )
            .await;
        assert_eq!(reply["error"]["code"], code, "{name}: {reply}");
    }
    /// The next event of this stream and name; others wait.
    async fn event(&mut self, name: &str) -> Value {
        let mut words = name.split(' ');
        let (stream, event) = (words.next().unwrap(), words.next().unwrap());
        loop {
            let found = self.waiting.iter().position(|(its_stream, text)| {
                its_stream == stream
                    && serde_json::from_str::<Value>(text.get()).unwrap()["event"] == event
            });
            if let Some((_, text)) = found.and_then(|at| self.waiting.remove(at)) {
                return self.keep(&format!("event {name}"), text.get());
            }
            match self.line(name).await {
                ServerMessage::Event { stream, event, .. } => {
                    self.waiting.push_back((stream, event));
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }
    fn forget_events(&mut self) {
        self.waiting.clear();
    }
}

async fn sessions(daemon: &mut Recorder, directory: &Path) {
    let begun = daemon
        .call("clipboard.session.begin no-window", json!(null))
        .await;
    daemon.event("clipboard.session fallback").await;
    let id = begun["session"]["id"].clone();
    daemon
        .call("clipboard.session.end", json!({"session_id":id, "more":1}))
        .await;
    daemon.event("clipboard.session completed end").await;
    std::fs::write(directory.join("window"), "").unwrap();
    let begun = daemon.call("clipboard.session.begin", json!({})).await;
    daemon.event("clipboard.session completed begin").await;
    let id = &begun["session"]["id"];
    let paste = json!({"entry_id":"fixture", "revision":1, "action":"paste", "session_id":id});
    daemon
        .call("clipboard.entry.action paste-prepared", paste)
        .await;
    daemon.event("clipboard.session paste-prepared").await;
    daemon.event("clipboard.operation paste-prepared").await;
    let session = json!({"session_id":id});
    daemon
        .call("clipboard.session.hidden", session.clone())
        .await;
    daemon.event("clipboard.session completed hidden").await;
    daemon.call("clipboard.session.wait", session).await;
    std::fs::remove_file(directory.join("window")).unwrap();
}

async fn history(daemon: &mut Recorder) {
    let query = "clipboard.history.query";
    daemon
        .call(&format!("{query} nothing"), json!({"query":"absent"}))
        .await;
    daemon
        .call(
            query,
            json!({"generation":LARGE, "offset":0, "limit":1, "query":"", "cursor_mode":false, "cursor":null}),
        )
        .await;
    daemon.call(&format!("{query} every-kind"), json!({})).await;
    let first = json!({"cursor_mode":true, "limit":9, "generation":3});
    let page = daemon.call(&format!("{query} cursor"), first.clone()).await;
    let mut last = first;
    last["cursor"] = page["history"]["next_cursor"].clone();
    daemon.call(&format!("{query} last-page"), last).await;
    let search = "clipboard.history.search";
    daemon
        .call(&format!("{search} nothing"), json!({"query":"absent"}))
        .await;
    let first = json!({"generation":LARGE, "limit":2, "query":"\"É\" "});
    let page = daemon.call(search, first).await;
    let next =
        json!({"offset":2, "limit":1, "snapshot_revision":page["search"]["snapshot_revision"]});
    daemon.call(&format!("{search} next-page"), next).await;
    daemon
        .call("clipboard.history.revision", json!({"any":true}))
        .await;
    for id in ["fixture", "quoting", "image", "files", "long"] {
        daemon
            .call(
                &format!("clipboard.entry.details {id}"),
                json!({"entry_id":id, "more":true}),
            )
            .await;
    }
    daemon
        .call("clipboard.entry.thumbnail", json!({"entry_id":"image"}))
        .await;
    let edge = json!({"entry_id":"image", "revision":1, "edge":64});
    daemon.call("clipboard.entry.thumbnail edge", edge).await;
}

async fn actions(daemon: &mut Recorder, backend: &Backend) {
    let action = |id: &str, action: &str| json!({"entry_id":id, "revision":1, "action":action, "session_id":null, "file_index":null});
    for (id, name) in [
        ("fixture", "copy"),
        ("fixture", "pin-current"),
        ("fixture", "unfavorite"),
        ("binary", "delete"),
    ] {
        daemon
            .call(&format!("clipboard.entry.action {name}"), action(id, name))
            .await;
        daemon
            .event(&format!("clipboard.operation completed {name}"))
            .await;
    }
    let begun = daemon
        .call("clipboard.session.begin copy-only", json!({}))
        .await;
    let session = begun["session"]["id"].clone();
    for (id, name) in [("fixture", "paste"), ("image", "image-as-file")] {
        let mut params = action(id, name);
        params["session_id"] = session.clone();
        daemon
            .call(&format!("clipboard.entry.action {name}"), params)
            .await;
        for stream in ["session", "operation"] {
            daemon
                .event(&format!("clipboard.{stream} completed {name}"))
                .await;
        }
    }

    let started = daemon
        .call(
            "clipboard.entry.action annotate",
            action("image", "annotate"),
        )
        .await;
    daemon.event("clipboard.operation started annotate").await;
    let id = started["operation"]["id"].as_str().unwrap();
    let status = json!({"operation_id":id});
    daemon
        .call("clipboard.operation.status started", status.clone())
        .await;
    let path = Some("/private/Pictures/annotated.png");
    backend.finish(id, "completed", "Annotated image saved", path, true);
    daemon.event("clipboard.operation completed annotate").await;
    daemon.call("clipboard.operation.status", status).await;

    for ended in ["failed", "cancelled", "unknown", "by-caller"] {
        let started = daemon
            .call(
                &format!("clipboard.capture.interactive {ended}"),
                json!({"mode":"region", "annotate":true}),
            )
            .await;
        daemon
            .event(&format!("clipboard.operation started {ended}"))
            .await;
        let id = started["operation"]["id"].as_str().unwrap();
        match ended {
            "failed" | "cancelled" => backend.finish(id, ended, QUOTING, None, false),
            // The backend no longer knows it.
            "unknown" => {
                backend.operations.lock().unwrap().remove(id);
                let status = json!({"operation_id":id});
                daemon
                    .call("clipboard.operation.status unknown", status)
                    .await;
            }
            _ => {
                let cancel = json!({"op":"cancel", "id":"cancel", "request_id":id});
                daemon.send("reply cancel-operation", cancel).await;
                // The transport sends no more events about it.
                continue;
            }
        }
        daemon.event(&format!("clipboard.operation {ended}")).await;
    }
    daemon
        .call(
            "clipboard.entries.delete",
            json!({"entries":[{"entry_id":"json", "revision":1, "more":1}, {"entry_id":"color", "revision":1}], "more":1}),
        )
        .await;
}

async fn edits(daemon: &mut Recorder) {
    let begin = json!({"entry_id":"fixture", "revision":1});
    let begun = daemon.call("clipboard.entry.edit.begin", begin).await;
    let edit = json!({"edit_id":begun["edit"]["id"]});
    daemon
        .call("clipboard.entry.edit.cancel", edit.clone())
        .await;
    daemon.call("clipboard.entry.edit.cancel again", edit).await;
    for (name, value) in [(" quoting", QUOTING), (" unpublished", "unpublished")] {
        for paste in ["", " paste"] {
            let begin = json!({"entry_id":"fixture"});
            let begun = daemon
                .call(&format!("clipboard.entry.edit.begin{paste}{name}"), begin)
                .await;
            let mut commit = json!({"edit_id":begun["edit"]["id"], "value":value});
            if !paste.is_empty() {
                let session = daemon
                    .call(&format!("clipboard.session.begin edit{name}"), json!({}))
                    .await;
                commit["paste_session_id"] = session["session"]["id"].clone();
            }
            daemon
                .call(&format!("clipboard.entry.edit.commit{paste}{name}"), commit)
                .await;
        }
    }
}

async fn policy(daemon: &mut Recorder) {
    let pause = json!({"paused":true, "private_mode":true});
    daemon
        .call("clipboard.capture.setPaused private", pause)
        .await;
    daemon.event("clipboard.capture.changed changed").await;
    let pause = json!({"paused":true, "more":1});
    daemon.call("clipboard.capture.setPaused", pause).await;
    let region = json!({"x":-10, "y":0, "width":1280, "height":720});
    daemon.call("clipboard.capture.screenshot", region).await;
    daemon
        .event("clipboard.capture.changed changed pause")
        .await;
    daemon
        .event("clipboard.capture.changed changed screenshot")
        .await;
    for (method, params) in [
        ("publishText", json!({"text":QUOTING})),
        (
            "publishSensitive",
            json!({"text":"123456", "expiry_seconds":30}),
        ),
        (
            "publishFiles",
            json!({"operation":"cut", "paths":["/private/one.txt"], "more":1}),
        ),
    ] {
        daemon
            .call(&format!("clipboard.selection.{method}"), params)
            .await;
    }
    daemon.call("clipboard.settings.get", json!([])).await;
    let prepared = daemon
        .call("clipboard.history.wipe.prepare", json!({}))
        .await;
    let commit = json!({"challenge_id":prepared["challenge"]["id"], "response":"WIPE"});
    daemon.call("clipboard.history.wipe.commit", commit).await;
}

async fn refusals(daemon: &mut Recorder) {
    let entry = |id: &str| json!({"entry_id":id, "revision":1});
    let action = |id: &str, action: &str| json!({"entry_id":id, "revision":1, "action":action});
    // The parameters are not an object, or lack a field: the text names types and fields.
    for method in clip_api::METHODS {
        if [
            "clipboard.session.begin",
            "clipboard.history.revision",
            "clipboard.settings.get",
            "clipboard.history.wipe.prepare",
        ]
        .contains(method)
        {
            continue;
        }
        for (name, params) in [
            ("null", json!(null)),
            ("text", json!("text")),
            ("list", json!([])),
        ] {
            daemon
                .refused(&format!("{method} {name}"), "validation-error", params)
                .await;
        }
        let without_any = [
            "clipboard.history.query",
            "clipboard.history.search",
            "clipboard.settings.update",
        ];
        if !without_any.contains(method) {
            daemon
                .refused(&format!("{method} empty"), "validation-error", json!({}))
                .await;
        }
    }
    let id = |length: usize| "x".repeat(length);
    for (name, code, params) in [
        ("history.query field", "validation-error", json!({"more":1})),
        (
            "history.query type",
            "validation-error",
            json!({"limit":-1}),
        ),
        (
            "history.query limit",
            "validation-error",
            json!({"limit":201}),
        ),
        (
            "history.query long",
            "validation-error",
            json!({"query":id(4097)}),
        ),
        (
            "history.query mixed",
            "validation-error",
            json!({"cursor":"x"}),
        ),
        (
            "history.query offset",
            "validation-error",
            json!({"cursor_mode":true, "offset":1}),
        ),
        (
            "history.query stale",
            "stale-cursor",
            json!({"cursor_mode":true, "cursor":"x"}),
        ),
        (
            "history.search field",
            "validation-error",
            json!({"cursor":null}),
        ),
        (
            "history.search limit",
            "validation-error",
            json!({"limit":0}),
        ),
        (
            "history.search long",
            "validation-error",
            json!({"query":id(4097)}),
        ),
        (
            "history.search stale",
            "stale-cursor",
            json!({"offset":1, "snapshot_revision":"1"}),
        ),
        ("history.other", "unsupported-method", json!({})),
        ("history.wipe.other", "unsupported-method", json!({})),
        ("session.other", "unsupported-method", json!({})),
        (
            "session.hidden unknown",
            "stale-target",
            json!({"session_id":"x"}),
        ),
        (
            "session.wait unknown",
            "stale-target",
            json!({"session_id":"x"}),
        ),
        ("entry.other", "unsupported-method", json!({})),
        ("entry.edit.other", "unsupported-method", json!({})),
        ("entry.details unknown", "entry-not-found", entry("x")),
        ("entry.details nameless", "validation-error", entry("")),
        (
            "entry.details stale",
            "stale-entry",
            json!({"entry_id":"fixture", "revision":2}),
        ),
        (
            "entry.thumbnail stale",
            "stale-action",
            json!({"entry_id":"image", "revision":2}),
        ),
        (
            "entry.action other",
            "validation-error",
            action("html", "other"),
        ),
        (
            "entry.action no-session",
            "validation-error",
            action("html", "paste"),
        ),
        (
            "entry.action failed",
            "operation-failed",
            action("html", "cleanup"),
        ),
        (
            "entry.action link",
            "invalid-entry",
            action("link", "open-url"),
        ),
        (
            "entry.action file",
            "entry-not-found",
            action("files", "open-file"),
        ),
        (
            "entry.action no-file",
            "validation-error",
            json!({"entry_id":"files", "revision":1, "action":"open-file", "file_index":7}),
        ),
        ("entry.edit.begin image", "edit-error", entry("image")),
        ("entry.edit.begin long", "edit-error", entry("long")),
        (
            "entry.edit.commit unknown",
            "edit-error",
            json!({"edit_id":"x", "value":""}),
        ),
        (
            "entries.delete none",
            "validation-error",
            json!({"entries":[]}),
        ),
        (
            "entries.delete null-entry",
            "validation-error",
            json!({"entries":[null]}),
        ),
        (
            "entries.delete twice",
            "validation-error",
            json!({"entries":[entry("link"), entry("link")]}),
        ),
        (
            "entries.delete stale",
            "stale-action",
            json!({"entries":[{"entry_id":"link", "revision":2}]}),
        ),
        (
            "capture.setPaused resume",
            "settings-error",
            json!({"paused":false}),
        ),
        (
            "capture.screenshot large",
            "validation-error",
            json!({"x":0, "y":0, "width":16384, "height":16384}),
        ),
        (
            "capture.interactive mode",
            "validation-error",
            json!({"mode":"window"}),
        ),
        (
            "capture.interactive field",
            "validation-error",
            json!({"mode":"screen", "more":1}),
        ),
        (
            "selection.publishText none",
            "validation-error",
            json!({"text":""}),
        ),
        (
            "selection.publishText field",
            "validation-error",
            json!({"text":"x", "more":1}),
        ),
        (
            "selection.publishSensitive short",
            "validation-error",
            json!({"text":"x", "expiry_seconds":1}),
        ),
        (
            "selection.publishSensitive field",
            "validation-error",
            json!({"text":"x", "expiry_seconds":10, "more":1}),
        ),
        (
            "selection.publishFiles relative",
            "validation-error",
            json!({"operation":"copy", "paths":["one.txt"]}),
        ),
        (
            "selection.publishFiles operation",
            "validation-error",
            json!({"operation":"move", "paths":["/one.txt"]}),
        ),
        (
            "settings.update range",
            "settings-error",
            json!({"max_entries":0}),
        ),
        (
            "settings.update store",
            "backend-unavailable",
            json!({"max_entries":7, "more":1}),
        ),
        (
            "history.wipe.commit word",
            "validation-error",
            json!({"challenge_id":"x", "response":"wipe"}),
        ),
        (
            "history.wipe.commit unknown",
            "stale-action",
            json!({"challenge_id":"x", "response":"WIPE"}),
        ),
        (
            "operation.status unknown",
            "operation-unknown",
            json!({"operation_id":"x"}),
        ),
        (
            "operation.status long",
            "validation-error",
            json!({"operation_id":id(257)}),
        ),
        (
            "operation.status field",
            "validation-error",
            json!({"operation_id":"x", "more":1}),
        ),
        ("settings.other", "unsupported-method", json!({})),
    ] {
        daemon
            .refused(&format!("clipboard.{name}"), code, params)
            .await;
    }
    daemon
        .refused("other", "unsupported-method", json!({}))
        .await;
    for (name, code, request) in [
        (
            "long-method",
            "request-too-large",
            json!({"op":"call", "id":"call", "method":id(257), "params":{}}),
        ),
        (
            "subscribe",
            "unsupported-stream",
            json!({"op":"subscribe", "id":"s", "streams":["clipboard.other"]}),
        ),
        (
            "cancel",
            "request-not-found",
            json!({"op":"cancel", "id":"c", "request_id":"x"}),
        ),
        (
            "cancel long",
            "validation-error",
            json!({"op":"cancel", "id":"c", "request_id":id(257)}),
        ),
    ] {
        let reply = daemon.send(&format!("error {name}"), request).await;
        assert_eq!(reply["error"]["code"], code, "{name}: {reply}");
    }
}

/// Reservations are taken before the parameters are read, so this is `busy`.
async fn too_many_operations(daemon: &mut Recorder) {
    let start = json!({"mode":"screen"});
    for _ in 0..16 {
        let start = json!({"op":"call", "id":"call",
            "method":"clipboard.capture.interactive", "params":start});
        daemon.send("reply again", start).await;
        daemon.sent.pop();
    }
    daemon
        .refused("clipboard.capture.interactive busy", "busy", start)
        .await;
    daemon
        .refused(
            "clipboard.capture.interactive busy-null",
            "busy",
            json!(null),
        )
        .await;
    daemon
        .refused(
            "clipboard.entry.action busy",
            "busy",
            json!({"action":"annotate"}),
        )
        .await;
    daemon.forget_events();
}

/// A daemon that stops has no settings. Which refusal comes first shows what it reads first.
async fn while_stopping(fixture: &Fixture, daemon: &mut Recorder) {
    fixture.api.stop_capture().await.unwrap();
    for method in clip_api::METHODS {
        if *method == "clipboard.history.revision" {
            continue; // Counts what the observer happened to see.
        }
        let name = format!("{method} stopping");
        let request = json!({"op":"call", "id":"call", "method":method, "params":null});
        let reply = daemon.send("", request).await;
        let (_, text) = daemon.sent.pop().unwrap();
        let kind = if reply["ok"] == true {
            "reply"
        } else {
            "error"
        };
        daemon.sent.push((format!("{kind} {name}"), text));
    }
    for method in ["clipboard.entry.other", "clipboard.history.wipe.other"] {
        let request = json!({"op":"call", "id":"call", "method":method, "params":{}});
        daemon
            .send(&format!("error {method} stopping"), request)
            .await;
    }
}

/// A subscriber on the bus that falls behind both kinds of events.
async fn gaps(fixture: &Fixture, daemon: &mut Recorder) {
    let bus = fixture._bus.connect().await;
    let proxy = zbus::Proxy::new(&bus, BUS_NAME, OBJECT_PATH, INTERFACE)
        .await
        .unwrap();
    let mut signals = proxy.receive_signal("Event").await.unwrap();
    let mut next = async |stream: &str, event: &str| loop {
        let message = timeout(DEADLINE, signals.next()).await.unwrap().unwrap();
        let (its_stream, text): (String, String) = message.body().deserialize().unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        if its_stream == stream && value["event"] == event && value["data"]["reason"] != "initial" {
            return text;
        }
    };
    let reply: String = proxy
        .call("Subscribe", &(clip_api::STREAMS,))
        .await
        .unwrap();
    daemon.keep("reply subscribe bus", &reply);
    // To its first subscriber the daemon reports the history once more by itself, within its
    // poll. That must be through before events are counted below; no other follows.
    next(clip_api::stream::CURRENT, "changed").await;
    let published: String = proxy
        .call("Publish", &("text/plain", b"bytes".to_vec()))
        .await
        .unwrap();
    daemon.keep("reply clipboard.selection.publish", &published);
    let text = next(clip_api::stream::OPERATION, "completed").await;
    daemon.keep("event clipboard.operation completed publish", &text);
    for (name, mime, bytes) in [("none", "text/plain", b"".as_slice()), ("mime", "", b"x")] {
        let refused: String = proxy.call("Publish", &(mime, bytes)).await.unwrap();
        daemon.keep(
            &format!("error clipboard.selection.publish {name}"),
            &refused,
        );
    }

    // Nothing here waits, so the subscriber cannot run in between: 70 events, of which
    // the channel keeps 64.
    let copy = json!({"entry_id":"html", "revision":1, "action":"copy"});
    let owner = bus.unique_name().unwrap().to_string();
    tokio::task::unconstrained(async {
        for _ in 0..70 {
            let reply = fixture
                .api
                .dispatch_owned("clipboard.entry.action", copy.clone(), Some(owner.clone()))
                .await;
            assert_eq!(reply["ok"], true, "{reply}");
        }
    })
    .await;
    for stream in ["operation", "capture.changed", "session"] {
        let text = next(&format!("clipboard.{stream}"), "gap").await;
        daemon.keep(&format!("event clipboard.{stream} gap"), &text);
    }
    let interface = fixture
        .server
        .object_server()
        .interface::<_, ClipDaemon>(OBJECT_PATH)
        .await
        .unwrap();
    let changes = interface.get().await.history_events.clone();
    for _ in 0..40 {
        let _ = changes.send(HistoryUpdate::Changed(
            clip_api::events::HistoryChange::lagged(0),
        ));
    }
    for (stream, event) in [("history", "reset"), ("current", "changed")] {
        let stream = format!("clipboard.{stream}.changed");
        let text = next(&stream, event).await;
        daemon.keep(&format!("event {stream} {event} lagged"), &text);
    }
}

/// Refusals for which a daemon would have to be broken or a caller gone.
async fn rare_refusals(fixture: &Fixture, daemon: &mut Recorder) {
    let gone = fixture
        .owners
        .dispatch(
            &fixture.api,
            "clipboard.settings.get",
            json!({}),
            ":1.999".into(),
        )
        .await;
    daemon.keep("error owner-unavailable", &gone.to_string());
    let lost = crate::daemon::outcome_unknown();
    daemon.keep("error outcome-unknown", &lost.to_string());
    for code in ["search-failed", "history-unavailable", "superseded"] {
        let error = clip_api::replies::error(
            clip_api::replies::ErrorCode::parse(code).unwrap(),
            format!("Example {code}"),
        );
        daemon.keep(&format!("error {code}"), &error.to_string());
    }
}

async fn record(directory: &Path) -> Vec<(String, String)> {
    let backend = Backend::new(entries());
    let fixture = Fixture::with_settings(backend.clone(), SettingsManager::isolated()).await;
    let (stop, task) = fixture.listen(config()).await;
    let mut daemon = Recorder::new(&fixture).await;
    let subscribe = json!({"op":"subscribe", "id":"s", "streams":clip_api::STREAMS});
    let subscribed = daemon.send("reply subscribe", subscribe.clone()).await;
    for stream in clip_api::STREAMS {
        daemon.event(&format!("{stream} subscribed")).await;
    }
    daemon
        .event("clipboard.history.changed reset initial")
        .await;
    daemon
        .event("clipboard.current.changed changed initial")
        .await;
    // The first look of the observer. Later ones count what it happened to see.
    daemon.event("clipboard.history.changed reset").await;
    daemon.event("clipboard.current.changed changed").await;
    sessions(&mut daemon, directory).await;
    history(&mut daemon).await;
    actions(&mut daemon, &backend).await;
    edits(&mut daemon).await;
    daemon.forget_events();
    refusals(&mut daemon).await;
    daemon.forget_events();

    backend.offline.store(true, SeqCst);
    for name in ["clipboard.history.changed", "clipboard.current.changed"] {
        daemon.event(&format!("{name} unavailable")).await;
    }
    for name in [
        "clipboard.history.query",
        "clipboard.history.revision",
        "clipboard.history.search",
    ] {
        daemon
            .refused(&format!("{name} offline"), "backend-unavailable", json!({}))
            .await;
    }
    backend.offline.store(false, SeqCst);

    daemon.forget_events();
    policy(&mut daemon).await;
    too_many_operations(&mut daemon).await;
    while_stopping(&fixture, &mut daemon).await;
    let id = &subscribed["data"]["subscription"]["id"];
    let cancel = json!({"op":"cancel", "id":"c", "request_id":id});
    daemon.send("reply cancel-subscription", cancel).await;
    fixture.subscriptions.shutdown().await;
    let late = daemon.send("error subscribe late", subscribe).await;
    assert_eq!(late["error"]["code"], "subscription-unavailable");
    let sent = std::mem::take(&mut daemon.sent);
    drop(daemon);
    fixture.shutdown(stop, task).await;
    sent
}

/// What a caller sees that is slow, and what is seldom said. Another daemon, for a burst of
/// events ends the connection of a subscriber on the socket.
async fn record_gaps() -> Vec<(String, String)> {
    let fixture = Fixture::new(Backend::new(entries())).await;
    let (stop, task) = fixture.listen(config()).await;
    let mut daemon = Recorder::new(&fixture).await;
    gaps(&fixture, &mut daemon).await;
    rare_refusals(&fixture, &mut daemon).await;
    let sent = std::mem::take(&mut daemon.sent);
    drop(daemon);
    fixture.shutdown(stop, task).await;
    sent
}

/// Settings beside a real store: the limits it keeps, a file that cannot be read, a
/// capture that lost something, and one that does not start again after a wipe.
async fn record_settings(directory: &Path) -> Vec<(String, String)> {
    let state = directory.join("state/clip-daemon");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("settings.json"), "not json").unwrap();
    let store = HistoryStore::open(&directory.join("store/history.db")).unwrap();
    let settings = SettingsManager::with_store(
        Some(state.join("settings.json")),
        Arc::new(Dropping),
        store.clone(),
    );
    let fixture = Fixture::with_settings(Backend::new(entries()), settings).await;
    let (stop, task) = fixture.listen(config()).await;
    let mut daemon = Recorder::new(&fixture).await;
    daemon
        .call("clipboard.settings.get unreadable", json!({}))
        .await;
    let all = json!({"max_entries":7, "max_favorites":3, "max_entry_bytes":65536,
        "collapse_self_echoes":false, "more":1});
    daemon.call("clipboard.settings.update", all).await;
    let none = json!({"max_entries":null});
    daemon.call("clipboard.settings.update nothing", none).await;
    daemon.call("clipboard.settings.get store", json!({})).await;
    let limits = store.policy().unwrap();
    let admission = true;
    store
        .apply_policy(StorePolicy {
            admission,
            ..limits
        })
        .unwrap();
    for text in ["one", "two", "three"] {
        store.insert("text/plain", text.as_bytes()).unwrap();
    }
    let less = json!({"max_entries":1});
    daemon.call("clipboard.settings.update removed", less).await;
    // Capture says it is still paused, so resuming it cannot be verified.
    daemon
        .refused(
            "clipboard.capture.setPaused unverified",
            "settings-error",
            json!({"paused":false}),
        )
        .await;
    let prepared = daemon
        .call("clipboard.history.wipe.prepare store", json!({}))
        .await;
    let commit = json!({"challenge_id":prepared["challenge"]["id"], "response":"WIPE"});
    daemon
        .call("clipboard.history.wipe.commit warning", commit)
        .await;
    let sent = std::mem::take(&mut daemon.sent);
    drop(daemon);
    fixture.shutdown(stop, task).await;
    sent
}

/// Runs this test again with nothing of the host in its environment.
fn in_private(directory: &Path) -> std::process::Output {
    let tools = directory.join("tools");
    std::fs::create_dir(&tools).unwrap();
    let find = |name: &str| {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|path| path.join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("{name} is needed"))
            .canonicalize()
            .unwrap()
    };
    symlink(find("dbus-daemon"), tools.join("dbus-daemon")).unwrap();
    let helper = tools.join("hyprctl");
    let script = r#"
[ "$1" = dispatch ] && { printf 'ok\n'; exit; }
[ -e "$HOME/window" ] || exit 1
printf '%s\n' '{"address":"0x123","class":"private-fixture"}'
"#;
    std::fs::write(&helper, format!("#!{}{script}", find("bash").display())).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", THIS_TEST, "--nocapture"])
        .env_clear()
        .env("CLIP_WIRE_DIRECTORY", directory)
        .env("HOME", directory)
        .env("PATH", tools)
        .env("WAYLAND_DISPLAY", "nonexistent-clip-wire-wayland");
    for name in ["CACHE", "CONFIG", "DATA", "STATE"] {
        let folder = directory.join(name.to_lowercase());
        command.env(format!("XDG_{name}_HOME"), folder);
    }
    command.env("XDG_RUNTIME_DIR", directory.join("runtime"));
    for name in ["SESSION", "SYSTEM"] {
        command.env(
            format!("DBUS_{name}_BUS_ADDRESS"),
            "unix:path=/nonexistent-clip-wire-bus",
        );
    }
    if let Some(file) = std::env::var_os("CLIP_WIRE_RECORD") {
        command.env("CLIP_WIRE_RECORD", file);
    }
    command.output().unwrap()
}

#[test]
fn every_message_keeps_its_exact_text_on_the_socket() {
    let Some(directory) = std::env::var_os("CLIP_WIRE_DIRECTORY").map(PathBuf::from) else {
        let directory = tempfile::tempdir().unwrap();
        let output = in_private(&directory.path().canonicalize().unwrap());
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };
    let sent = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut sent = record(&directory).await;
            sent.extend(record_gaps().await);
            sent.extend(record_settings(&directory).await);
            sent
        });
    if let Some(file) = std::env::var_os("CLIP_WIRE_RECORD") {
        let lines = sent.iter().map(|(name, text)| format!("{name}\t{text}\n"));
        std::fs::write(file, lines.collect::<String>()).unwrap();
        return;
    }
    let mut frozen = FROZEN.lines();
    for (name, text) in &sent {
        let line = format!("{name}\t{text}");
        assert_eq!(Some(line.as_str()), frozen.next(), "{name}");
    }
    assert_eq!(frozen.next(), None, "a message is no longer sent");
}
