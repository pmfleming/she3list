//! Shared image-operation lifecycle: registration, cancellation and commit draining.
use std::time::{Duration, Instant};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    future::Future,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU8, Ordering},
    },
};
use tokio::{
    sync::{Notify, broadcast, oneshot},
    task::JoinHandle,
};

use crate::{
    backend::{BackendResult, operation_error},
    editor::ImageEditorCommand,
    model::{OperationKind, OperationResult, OperationStatus, operation},
};

pub(super) struct Operations {
    editor: ImageEditorCommand,
    active: Mutex<OperationState>,
    events: broadcast::Sender<OperationResult>,
}

impl Default for Operations {
    fn default() -> Self {
        Self::new(ImageEditorCommand::default())
    }
}

impl Operations {
    pub fn new(editor: ImageEditorCommand) -> Self {
        Self {
            editor,
            active: Mutex::default(),
            events: broadcast::channel(64).0,
        }
    }
}

#[derive(Default)]
struct OperationState {
    active: HashMap<String, OperationTask>,
    cancelling: HashMap<String, (OperationResult, Arc<OperationControl>)>,
    terminal: VecDeque<(Instant, OperationResult)>,
}

impl OperationState {
    fn retain(&mut self, result: OperationResult) {
        self.prune();
        if self.terminal.len() == 256 {
            self.terminal.pop_front();
        }
        self.terminal.push_back((Instant::now(), result));
    }

    fn prune(&mut self) {
        while self
            .terminal
            .front()
            .is_some_and(|(at, _)| at.elapsed() >= Duration::from_secs(300))
        {
            self.terminal.pop_front();
        }
    }
}

struct OperationTask {
    initial: OperationResult,
    control: Arc<OperationControl>,
    handle: JoinHandle<()>,
    files: Vec<PathBuf>,
}

impl Drop for OperationTask {
    fn drop(&mut self) {
        remove_files(&self.files);
    }
}

fn remove_files(paths: &[PathBuf]) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

pub(super) struct OperationCompletion {
    pub status: OperationStatus,
    pub message: String,
    pub warning: Option<String>,
}

impl Operations {
    pub async fn edit(&self, input: &Path, output: &Path) -> BackendResult<()> {
        self.editor
            .run(input, output)
            .await
            .map_err(operation_error)
    }

    fn active(&self) -> BackendResult<MutexGuard<'_, OperationState>> {
        self.active
            .lock()
            .map_err(|_| operation_error("Clipboard operation state is unavailable"))
    }

    pub fn active_ids(&self) -> BackendResult<std::collections::HashSet<String>> {
        let state = self.active()?;
        Ok(state
            .active
            .keys()
            .chain(state.cancelling.keys())
            .cloned()
            .collect())
    }

    pub fn status(&self, id: &str) -> BackendResult<Option<OperationResult>> {
        let mut state = self.active()?;
        state.prune();
        Ok(state
            .active
            .get(id)
            .map(|task| task.initial.clone())
            .or_else(|| state.cancelling.get(id).map(|(result, _)| result.clone()))
            .or_else(|| {
                state
                    .terminal
                    .iter()
                    .find(|(_, result)| result.id == id)
                    .map(|(_, result)| result.clone())
            }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OperationResult> {
        self.events.subscribe()
    }

    pub fn contains(&self, kind: OperationKind) -> BackendResult<bool> {
        let state = self.active()?;
        Ok(state.active.values().any(|task| task.initial.kind == kind)
            || state
                .cancelling
                .values()
                .any(|(result, _)| result.kind == kind))
    }

    // Callers hold the backend operation gate across staging and launch. The
    // start barrier guarantees registration and the started event precede work.
    pub fn launch<W, A>(
        self: &Arc<Self>,
        kind: OperationKind,
        message: &str,
        files: Vec<PathBuf>,
        work: impl FnOnce(Arc<OperationControl>) -> W + Send + 'static,
        after: impl FnOnce(OperationResult) -> A + Send + 'static,
    ) -> BackendResult<OperationResult>
    where
        W: Future<Output = BackendResult<OperationCompletion>> + Send + 'static,
        A: Future<Output = ()> + Send + 'static,
    {
        let mut active = self.active().inspect_err(|_| remove_files(&files))?;
        let mut operation = crate::model::completed(kind, message);
        operation.status = OperationStatus::Started;
        let id = operation.id.clone();
        let control = Arc::new(OperationControl::default());
        let guard = control.clone();
        let operations = self.clone();
        let (start, ready) = oneshot::channel();
        let handle = tokio::spawn(async move {
            if let Some(event) = operations.complete((id, kind), ready, guard, work).await {
                after(event).await;
            }
        });
        active.active.insert(
            operation.id.clone(),
            OperationTask {
                initial: operation.clone(),
                control,
                handle,
                files,
            },
        );
        drop(active);
        let _ = self.events.send(operation.clone());
        start
            .send(())
            .map_err(|_| operation_error("Clipboard operation could not start"))?;
        Ok(operation)
    }

    // Claim under the same lock as cancellation: only one path may emit a
    // terminal event and remove staged files. Publish before waking waiters.
    async fn complete<W>(
        &self,
        (id, kind): (String, OperationKind),
        ready: oneshot::Receiver<()>,
        control: Arc<OperationControl>,
        work: impl FnOnce(Arc<OperationControl>) -> W,
    ) -> Option<OperationResult>
    where
        W: Future<Output = BackendResult<OperationCompletion>>,
    {
        let result = match ready.await {
            Ok(()) => work(control.clone()).await,
            Err(_) => Err(operation_error("Clipboard operation could not start")),
        };
        let event = self.active().ok().and_then(|mut state| {
            state.active.remove(&id)?;
            let event = match result {
                Ok(completion) => {
                    let mut event = operation(id, kind, completion.status, completion.message);
                    event.warning = completion.warning;
                    event
                }
                Err(error) => operation(id, kind, OperationStatus::Failed, error.to_string()),
            };
            state.retain(event.clone());
            let _ = self.events.send(event.clone());
            Some(event)
        });
        control.finish();
        event
    }

    pub async fn cancel(self: &Arc<Self>, id: &str) -> BackendResult<bool> {
        let operation = {
            let mut active = self.active()?;
            if !active
                .active
                .get(id)
                .is_some_and(|task| task.control.cancel())
            {
                // Committing jobs retain their files and report their real outcome.
                return Ok(false);
            }
            let task = active.active.remove(id);
            if let Some(task) = &task {
                active
                    .cancelling
                    .insert(id.into(), (task.initial.clone(), task.control.clone()));
            }
            task
        };
        let Some(task) = operation else {
            return Ok(false);
        };
        let operations = self.clone();
        let id = id.to_owned();
        // Cancellation cleanup retains ownership even if its waiter disappears.
        tokio::spawn(async move { operations.finish_cancel(id, task).await })
            .await
            .map_err(operation_error)?
    }

    async fn finish_cancel(&self, id: String, mut task: OperationTask) -> BackendResult<bool> {
        task.handle.abort();
        let _ = (&mut task.handle).await;
        let control = task.control.clone();
        let kind = task.initial.kind;
        drop(task);
        let event = operation(
            id.clone(),
            kind,
            OperationStatus::Cancelled,
            "Image operation cancelled",
        );
        let mut state = self.active()?;
        state.cancelling.remove(&id);
        state.retain(event.clone());
        let _ = self.events.send(event);
        control.finish();
        Ok(true)
    }

    pub async fn stop(self: &Arc<Self>) -> BackendResult<()> {
        let active: Vec<_> = {
            let state = self.active()?;
            state
                .active
                .iter()
                .map(|(id, task)| (id.clone(), task.control.clone()))
                .chain(
                    state
                        .cancelling
                        .iter()
                        .map(|(id, (_, control))| (id.clone(), control.clone())),
                )
                .collect()
        };
        for (id, control) in active {
            if !self.cancel(&id).await? {
                // The committing job needs the backend transaction lock; never
                // hold it while draining operations.
                control.wait().await;
            }
        }
        Ok(())
    }
}

impl super::HistoryBackend {
    pub(super) fn runtime_directory(&self, child: &str) -> BackendResult<PathBuf> {
        let root = self.config.runtime_dir.as_ref();
        let root = root.ok_or_else(|| operation_error("XDG_RUNTIME_DIR is unavailable"))?;
        private_directory(root.join(child))
    }
}

/// A folder that nobody else may enter. Folders above it that are missing are made the same,
/// each private from the start.
pub(super) fn private_directory(path: PathBuf) -> BackendResult<PathBuf> {
    let mut new = fs::DirBuilder::new();
    let made = new.recursive(true).mode(0o700).create(&path);
    made.map_err(operation_error)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(operation_error)?;
    Ok(path)
}

pub(super) fn private_file(path: &Path) -> BackendResult<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(operation_error)
}

pub(super) fn unique_path(directory: &Path, extension: &str) -> PathBuf {
    directory.join(format!("clipboard-{}.{}", uuid::Uuid::new_v4(), extension))
}

const EDITING: u8 = 0;
const COMMITTING: u8 = 1;
const CANCELLED: u8 = 2;
const FINISHED: u8 = 3;

#[derive(Default)]
pub(super) struct OperationControl {
    phase: AtomicU8,
    finished: Notify,
}

impl OperationControl {
    pub fn begin_commit(&self) -> bool {
        self.phase
            .compare_exchange(EDITING, COMMITTING, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    fn cancel(&self) -> bool {
        self.phase
            .compare_exchange(EDITING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    fn finish(&self) {
        self.phase.store(FINISHED, Ordering::SeqCst);
        self.finished.notify_waiters();
    }

    async fn wait(&self) {
        loop {
            let notified = self.finished.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.phase.load(Ordering::SeqCst) == FINISHED {
                return;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
const ANNOTATE: OperationKind = OperationKind::Entry(crate::model::EntryAction::Annotate);

#[cfg(test)]
impl super::HistoryBackend {
    pub(crate) fn test_operation(
        &self,
        finish: oneshot::Receiver<bool>,
    ) -> BackendResult<OperationResult> {
        self.operations.launch(
            ANNOTATE,
            "Started",
            vec![],
            move |_| async move {
                if !finish.await.map_err(operation_error)? {
                    return Err(operation_error("Injected failure"));
                }
                Ok(OperationCompletion {
                    status: OperationStatus::Completed,
                    message: "Done".into(),
                    warning: None,
                })
            },
            |_| async {},
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ANNOTATE, OperationCompletion, OperationStatus, Operations};
    use std::{fs, sync::Arc, time::Duration};

    #[tokio::test]
    async fn cancellation_removes_files_and_emits_one_terminal_event() {
        for start_first in [false, true] {
            let operations = Arc::new(Operations::default());
            let mut events = operations.subscribe();
            let directory = tempfile::tempdir().unwrap();
            let staged = directory.path().join("staged.png");
            fs::write(&staged, b"fixture").unwrap();
            let (started, running) = tokio::sync::oneshot::channel();
            let operation = operations
                .launch(
                    ANNOTATE,
                    "Started",
                    vec![staged.clone()],
                    move |_| async move {
                        let _ = started.send(());
                        std::future::pending().await
                    },
                    |_| async {},
                )
                .unwrap();
            assert_eq!(events.try_recv().unwrap().status, OperationStatus::Started);
            if start_first {
                running.await.unwrap();
            }
            assert!(operations.cancel(&operation.id).await.unwrap());
            assert!(!operations.cancel(&operation.id).await.unwrap());
            let event = events.try_recv().unwrap();
            assert_eq!(event.status, OperationStatus::Cancelled);
            assert_eq!(event.id, operation.id);
            assert!(events.try_recv().is_err());
            assert!(!staged.exists());
            assert!(!operations.contains(ANNOTATE).unwrap());
        }
    }

    #[tokio::test]
    async fn cleanup_waits_for_a_blocking_commit_and_keeps_its_real_outcome() {
        let operations = Arc::new(Operations::default());
        let mut events = operations.subscribe();
        let directory = tempfile::tempdir().unwrap();
        let staged = directory.path().join("staged.png");
        fs::write(&staged, b"fixture").unwrap();
        let (release, blocked) = std::sync::mpsc::channel();
        let (entered, running) = tokio::sync::oneshot::channel();
        let operation = operations
            .launch(
                ANNOTATE,
                "Started",
                vec![staged.clone()],
                move |control| async move {
                    assert!(control.begin_commit());
                    tokio::task::spawn_blocking(move || {
                        let _ = entered.send(());
                        blocked.recv().unwrap();
                    })
                    .await
                    .unwrap();
                    Ok(OperationCompletion {
                        status: OperationStatus::Completed,
                        message: "Committed".into(),
                        warning: Some("Publication failed".into()),
                    })
                },
                |_| async {},
            )
            .unwrap();
        assert_eq!(events.try_recv().unwrap().status, OperationStatus::Started);
        running.await.unwrap();
        assert!(!operations.cancel(&operation.id).await.unwrap());
        assert!(operations.active_ids().unwrap().contains(&operation.id));
        assert!(staged.exists());
        assert!(events.try_recv().is_err());
        let other = operations.clone();
        let cleanup = tokio::spawn(async move { other.stop().await });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!cleanup.is_finished());
        release.send(()).unwrap();
        cleanup.await.unwrap().unwrap();
        let event = events.try_recv().unwrap();
        assert_eq!(event.status, OperationStatus::Completed);
        assert_eq!(event.warning.as_deref(), Some("Publication failed"));
        assert!(operations.active_ids().unwrap().is_empty());
        assert!(events.try_recv().is_err());
        assert!(!staged.exists());
    }
}
