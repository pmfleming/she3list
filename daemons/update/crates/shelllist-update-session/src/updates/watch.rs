use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use notify::{
    EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind},
};
use shelllist_daemon_core::watch::WatchBackoff;
use tokio::{sync::mpsc, time};

#[cfg(test)]
mod tests;

/// Changes arrive through the watch, so this safety net only covers a watch
/// that stalled silently (overflow and errors already rebuild it) and slow,
/// time-based projections such as the days-long retention cutoff. It bounds how
/// stale a missed event can leave the view. A wake against an unchanged store
/// starts no root reader (`shelllist_update_store::public` remembers replies).
pub(super) const RECONCILE_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// A worker that dies without a terminal record changes no file. While any job
/// or run is projected as running, re-project its liveness at the old cadence.
const ACTIVE_INTERVAL: Duration = Duration::from_secs(60);
/// Without a working watch nothing announces changes: poll (cheaply, against an
/// unchanged store) until a rate-limited reinstall succeeds.
const UNWATCHED_POLL: Duration = Duration::from_secs(2);
const COALESCE_WINDOW: Duration = Duration::from_millis(75);
const WORKER_DIRECTORIES: [&str; 3] = ["delayed", "history", "jobs"];

#[derive(Debug, PartialEq, Eq)]
struct Target {
    path: PathBuf,
    device: u64,
    inode: u64,
}

fn target(directory: &Path) -> Option<Target> {
    directory.ancestors().find_map(|path| {
        let metadata = path.metadata().ok()?;
        metadata.is_dir().then(|| Target {
            path: path.to_owned(),
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    })
}

// Reads must not invalidate their own snapshot. Close-after-write is useful
// for writers that publish in place; atomic replacements emit rename events.
fn invalidates(event: &notify::Event) -> bool {
    event.need_rescan()
        || !matches!(event.kind, EventKind::Access(_))
        || matches!(
            event.kind,
            EventKind::Access(AccessKind::Close(AccessMode::Write))
        )
}

fn signal(tx: &mpsc::Sender<()>, rebuild: &AtomicBool, result: notify::Result<notify::Event>) {
    match result {
        Ok(event) => {
            if !invalidates(&event) {
                return;
            }
            if event.need_rescan() {
                rebuild.store(true, Ordering::Relaxed);
            }
        }
        Err(error) => {
            tracing::debug!(%error, "NixOS update watch needs recovery");
            rebuild.store(true, Ordering::Relaxed);
        }
    }
    // One pending invalidation is enough. Keep recovery separately so a full
    // queue cannot discard an error/overflow behind an ordinary change.
    let _ = tx.try_send(());
}

struct EventPolicy {
    directory: PathBuf,
    rebuilds_only: bool,
}
impl EventPolicy {
    fn directory_changed(&self, path: &Path) -> bool {
        self.directory.starts_with(path)
            || (!self.rebuilds_only
                && path.parent() == Some(self.directory.as_path())
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| WORKER_DIRECTORIES.contains(&n)))
    }

    fn published(&self, path: &Path) -> bool {
        let Ok(path) = path.strip_prefix(&self.directory) else {
            return false;
        };
        let parent = path.parent().and_then(Path::to_str);
        let name = path.file_name().and_then(|name| name.to_str());
        match (self.rebuilds_only, parent, name) {
            (true, Some(""), Some(name)) => {
                matches!(
                    name,
                    "history.jsonl" | "manual-turso-v1.db" | "manual-turso-v1.db-wal"
                ) || name.ends_with(".run.json")
            }
            (false, Some(""), Some("updates-turso-v1.db" | "updates-turso-v1.db-wal")) => true,
            (false, Some("jobs" | "history"), Some(_)) => {
                path.extension().is_some_and(|ext| ext == "json")
            }
            (false, Some("delayed"), Some("readiness.json")) => true,
            _ => false,
        }
    }

    fn relevant(&self, event: &notify::Event) -> bool {
        event.need_rescan()
            || event.paths.is_empty()
            || event
                .paths
                .iter()
                .any(|path| self.directory_changed(path) || self.published(path))
    }

    fn topology_changed(&self, event: &notify::Event) -> bool {
        !self.rebuilds_only
            && (event.paths.is_empty()
                || event.paths.iter().any(|path| self.directory_changed(path)))
            && matches!(
                event.kind,
                EventKind::Create(CreateKind::Folder)
                    | EventKind::Remove(RemoveKind::Folder)
                    | EventKind::Any
                    | EventKind::Modify(ModifyKind::Name(_))
            )
    }

    fn signal(
        &self,
        tx: &mpsc::Sender<()>,
        rebuild: &AtomicBool,
        event: notify::Result<notify::Event>,
    ) {
        if event
            .as_ref()
            .is_ok_and(|event| self.topology_changed(event))
        {
            rebuild.store(true, Ordering::Relaxed);
        }
        if event.as_ref().map_or(true, |event| self.relevant(event)) {
            signal(tx, rebuild, event);
        }
    }
}

pub(super) struct Watch {
    watcher: Option<RecommendedWatcher>,
    target: Option<Target>,
    rebuild: Arc<AtomicBool>,
    tx: mpsc::Sender<()>,
    rx: mpsc::Receiver<()>,
    rebuilds_only: bool,
    recovery: WatchBackoff,
}

impl Watch {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel(1);
        Self {
            watcher: None,
            target: None,
            rebuild: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
            rebuilds_only: false,
            recovery: WatchBackoff::new(Instant::now()),
        }
    }

    pub(super) fn new_rebuilds() -> Self {
        Self {
            rebuilds_only: true,
            ..Self::new()
        }
    }

    pub(super) fn refresh(&mut self, directory: &Path) {
        self.refresh_at(directory, Instant::now());
    }

    fn refresh_at(&mut self, directory: &Path, now: Instant) {
        let next = target(directory);
        let invalidated = self.rebuild.swap(false, Ordering::Relaxed) || self.target != next;
        if invalidated && self.watcher.take().is_some() {
            self.target = None;
            self.recovery.failed(now);
            tracing::debug!(retry_at = ?self.recovery.deadline(), "update watch degraded; polling until recovery");
        }
        if self.watcher.is_some() || !self.recovery.ready(now) {
            return;
        }
        let Some(next) = next else {
            self.recovery.failed(now);
            return;
        };
        match self.install(directory, &next) {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                self.target = Some(next);
                self.recovery.started(now);
            }
            Err(error) => {
                self.recovery.failed(now);
                tracing::warn!(%error, path = %next.path.display(), "NixOS update watcher unavailable; polling continues");
            }
        }
    }

    fn install(&self, directory: &Path, next: &Target) -> anyhow::Result<RecommendedWatcher> {
        // Only published observations can change this view. Never traverse build
        // checkouts/caches, or let their size disable observation watches.
        let mut paths = vec![next.path.clone()];
        if !self.rebuilds_only && next.path == directory {
            for name in WORKER_DIRECTORIES {
                let path = directory.join(name);
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() => paths.push(path),
                    Ok(_) => {} // Do not follow descendant symlinks.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        let policy = EventPolicy {
            directory: directory.to_owned(),
            rebuilds_only: self.rebuilds_only,
        };
        let tx = self.tx.clone();
        let rebuild = Arc::clone(&self.rebuild);
        let mut watcher = RecommendedWatcher::new(
            move |event| policy.signal(&tx, &rebuild, event),
            notify::Config::default().with_follow_symlinks(false),
        )?;
        for path in paths.iter() {
            watcher.watch(path, RecursiveMode::NonRecursive)?;
        }
        tracing::debug!(watch_count = paths.len(), "update watcher installed");
        Ok(watcher)
    }

    /// How long to wait for an event before reconciling anyway.
    fn interval(&self, active: bool, now: Instant) -> Duration {
        match (&self.watcher, active) {
            (None, _) => self
                .recovery
                .deadline()
                .saturating_duration_since(now)
                .min(UNWATCHED_POLL),
            (Some(_), true) => ACTIVE_INTERVAL,
            (Some(_), false) => RECONCILE_INTERVAL,
        }
    }

    /// `active`: something is projected as running, whose death has no event.
    pub(super) async fn wait(&mut self, active: bool) {
        let interval = self.interval(active, Instant::now());
        if let Ok(Some(())) = time::timeout(interval, self.rx.recv()).await {
            // Fixed rather than trailing-edge debounce: sustained writes must
            // not postpone a snapshot indefinitely. A change during the next
            // read retains a permit for a follow-up snapshot.
            time::sleep(COALESCE_WINDOW).await;
            let _ = self.rx.try_recv();
        }
    }
}
