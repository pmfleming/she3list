//! What an operator, or a panel, can see.
use crate::{
    choice::Broken,
    engine, files,
    session::RecoveryRecord,
    shared::{Counts, Shared},
    snapshots::{self, SnapshotRecord},
};
use std::{path::PathBuf, sync::Arc};
use store_logic::lifecycle::State;

#[derive(Clone, Debug)]
pub struct NamespaceHealth {
    pub name: &'static str,
    pub state: State,
    /// The reason, unless the state is `Ok`.
    pub detail: String,
    pub queued: usize,
    pub queued_bytes: u64,
    /// Since this process started.
    pub counts: Counts,
}

/// One database file that this process uses.
#[derive(Clone, Debug)]
pub struct FileHealth {
    pub path: PathBuf,
    /// This process has it open.
    pub open: bool,
    pub detail: String,
    /// It cannot be opened, and somebody has to choose what to do.
    pub broken: Option<Broken>,
    /// The latest attempt of any process.
    pub last_snapshot: Option<SnapshotRecord>,
    /// The latest recovery by any process, and what it lost.
    pub last_recovery: Option<RecoveryRecord>,
}

/// The state of what this process uses. If every namespace has a file of its
/// own, that is only the files of its own namespaces.
#[derive(Clone, Debug)]
pub struct StoreHealth {
    /// This process has the database open. Of several files: every one.
    pub open: bool,
    /// Of several files: that of the first one that is not open.
    pub detail: String,
    /// The engine version this process uses. Everyone who shares a file must
    /// use the same.
    pub engine: &'static str,
    /// The namespaces this process writes.
    pub namespaces: Vec<NamespaceHealth>,
    /// The latest attempt of any process. Of several files: one that failed, or
    /// else the one that lies furthest back.
    pub last_snapshot: Option<SnapshotRecord>,
    /// The latest recovery by any process, and what it lost.
    pub last_recovery: Option<RecoveryRecord>,
    /// Rejected files kept for inspection. They are never deleted by the store.
    pub set_aside: Vec<PathBuf>,
    /// One for each file: one, or as many as there are namespaces.
    pub files: Vec<FileHealth>,
}

fn of_file(shared: &Shared) -> FileHealth {
    let (open, detail, broken) = {
        let inner = shared.inner();
        (inner.open, inner.detail.clone(), inner.broken.clone())
    };
    FileHealth {
        path: shared.layout.main(),
        open,
        detail,
        broken,
        last_snapshot: snapshots::last(&shared.layout),
        last_recovery: RecoveryRecord::read(&shared.layout),
    }
}

fn of_namespaces(shared: &Shared) -> Vec<NamespaceHealth> {
    let inner = shared.inner();
    let slots = inner.slots.iter();
    slots
        .map(|slot| NamespaceHealth {
            name: slot.registration.name,
            state: slot.core.state,
            detail: slot.detail.clone(),
            queued: slot.queue.len(),
            queued_bytes: slot.bytes,
            counts: slot.counts,
        })
        .collect()
}

/// The rejected files that belonged to this database.
fn set_aside(shared: &Shared) -> Vec<PathBuf> {
    let layout = &shared.layout;
    let own = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let main = layout.main();
        let main = main.file_name().unwrap_or_default().to_string_lossy();
        name.contains(files::SET_ASIDE)
            && (name.starts_with(&*main) || name.starts_with(&layout.snapshot_prefix()))
    };
    [layout.directory.clone(), layout.snapshots()]
        .into_iter()
        .flat_map(|directory| std::fs::read_dir(directory).into_iter().flatten())
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(own)
        .collect()
}

pub(crate) fn of(parts: &[Arc<Shared>]) -> StoreHealth {
    let files: Vec<FileHealth> = parts.iter().map(|part| of_file(part)).collect();
    let closed = files.iter().find(|file| !file.open);
    let detail = match (files.first(), closed) {
        (None, _) => "this process has no namespace, and so no database".into(),
        (_, Some(closed)) => closed.detail.clone(),
        (Some(first), None) => first.detail.clone(),
    };
    let mut set_aside: Vec<PathBuf> = parts.iter().flat_map(|part| set_aside(part)).collect();
    set_aside.sort();
    set_aside.dedup();
    StoreHealth {
        open: !files.is_empty() && closed.is_none(),
        detail,
        engine: engine::version().unwrap_or("unknown"),
        namespaces: parts.iter().flat_map(|part| of_namespaces(part)).collect(),
        last_snapshot: files
            .iter()
            .filter_map(|file| file.last_snapshot.clone())
            .min_by_key(|last| (last.result.is_ok(), last.attempted_ms)),
        last_recovery: files
            .iter()
            .filter_map(|file| file.last_recovery.clone())
            .max_by_key(|last| last.at_ms),
        set_aside,
        files,
    }
}
