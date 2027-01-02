//! What an operator, or a panel, can see.
use crate::{
    choice::Broken,
    engine, files,
    session::RecoveryRecord,
    shared::{Counts, Shared},
    snapshots::{self, SnapshotRecord},
};
use std::{path::PathBuf, sync::Arc};
use store_logic::{lifecycle::State, recovery::Copies};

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
    /// How often the namespace has become ready since this process started, see
    /// [`crate::Ready::opening`].
    pub openings: u64,
}

/// One database file that this process uses.
#[derive(Clone, Debug)]
pub struct FileHealth {
    pub path: PathBuf,
    /// This process has it open.
    pub open: bool,
    pub detail: String,
    /// What is kept beside it. Without snapshots there is nothing to go back to,
    /// and `last_snapshot` stays empty.
    pub copies: Copies,
    /// It cannot be opened, and somebody has to choose what to do.
    pub broken: Option<Broken>,
    /// The latest attempt of any process.
    pub last_snapshot: Option<SnapshotRecord>,
    /// The latest recovery by any process, and what it lost.
    pub last_recovery: Option<RecoveryRecord>,
    /// This process has opened it without its log: that was missing, and whoever was asked
    /// about it chose to try again. The changes that were only in there are lost. This is so
    /// until another database takes its place.
    pub without_log: bool,
    /// The log of another database lay beside it, one that was there before. This process has
    /// deleted it without a question, because nothing of that one may be kept
    /// ([`Copies::Never`]). This is so from the deletion on, also while a question about the
    /// other database is open, and until another one takes its place.
    pub deleted_log: bool,
    /// Logs that lay beside it and were not its own. None of them was read, and what is in
    /// them may be nowhere else, so the store keeps each for seven days. All of them go
    /// at once when somebody chooses to delete the database, and where nothing may be
    /// kept ([`Copies::Never`]), with the database that they lay beside.
    pub foreign_logs: Vec<SetAsideLog>,
}

/// A log that was set aside because it is not the one of the database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetAsideLog {
    pub path: PathBuf,
    /// When the store deletes it, in Unix milliseconds.
    pub until_ms: i64,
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
    /// Rejected files kept for inspection. The store does not delete them, except
    /// for a namespace that may keep nothing ([`Copies::Never`]). Those of
    /// [`FileHealth::foreign_logs`] are named here too, and go after seven days. Whoever
    /// wipes deletes all of these.
    pub set_aside: Vec<PathBuf>,
    /// One for each file: one, or as many as there are namespaces.
    pub files: Vec<FileHealth>,
}

fn of_file(shared: &Shared) -> FileHealth {
    let (open, detail, broken, without_log, deleted_log) = {
        let inner = shared.inner();
        let (detail, broken) = (inner.detail.clone(), inner.broken.clone());
        let logs = (inner.without_log, inner.deleted_log);
        (inner.open, detail, broken, logs.0, logs.1)
    };
    FileHealth {
        path: shared.layout.main(),
        open,
        detail,
        copies: shared.layout.copies,
        broken,
        last_snapshot: snapshots::last(&shared.layout),
        last_recovery: RecoveryRecord::read(&shared.layout),
        without_log,
        deleted_log,
        foreign_logs: files::foreign_logs(&shared.layout).unwrap_or_default(),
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
            openings: slot.openings,
        })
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
    let logs = files.iter().flat_map(|file| &file.foreign_logs);
    let mut set_aside: Vec<PathBuf> = parts
        .iter()
        .map(|part| &part.layout)
        .flat_map(|layout| {
            [layout.directory.clone(), layout.snapshots()]
                .map(|place| files::set_aside_in(layout, &place).unwrap_or_default())
        })
        .flatten()
        .chain(logs.map(|log| log.path.clone()))
        .collect();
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
