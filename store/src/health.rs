//! What an operator, or a panel, can see.
use crate::{
    engine, files,
    session::RecoveryRecord,
    shared::{Counts, Shared},
    snapshots::{self, SnapshotRecord},
};
use std::path::PathBuf;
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

#[derive(Clone, Debug)]
pub struct StoreHealth {
    /// This process has the database open.
    pub open: bool,
    pub detail: String,
    /// The engine version this process uses. Everyone who shares the file must
    /// use the same.
    pub engine: &'static str,
    /// The namespaces this process writes.
    pub namespaces: Vec<NamespaceHealth>,
    /// The latest attempt of any process.
    pub last_snapshot: Option<SnapshotRecord>,
    /// The latest recovery by any process, and what it lost.
    pub last_recovery: Option<RecoveryRecord>,
    /// Rejected files kept for inspection. They are never deleted by the store.
    pub set_aside: Vec<PathBuf>,
}

pub(crate) fn of(shared: &Shared) -> StoreHealth {
    let (open, detail, namespaces) = {
        let inner = shared.inner();
        let namespaces = inner
            .slots
            .iter()
            .map(|slot| NamespaceHealth {
                name: slot.registration.name,
                state: slot.core.state,
                detail: slot.detail.clone(),
                queued: slot.queue.len(),
                queued_bytes: slot.bytes,
                counts: slot.counts,
            })
            .collect();
        (inner.open, inner.detail.clone(), namespaces)
    };
    let mut set_aside = Vec::new();
    for directory in [shared.layout.directory.clone(), shared.layout.snapshots()] {
        set_aside.extend(
            std::fs::read_dir(directory)
                .into_iter()
                .flatten()
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| path.to_string_lossy().contains(files::SET_ASIDE)),
        );
    }
    set_aside.sort();
    StoreHealth {
        open,
        detail,
        namespaces,
        engine: engine::version().unwrap_or("unknown"),
        last_snapshot: snapshots::last(&shared.layout),
        last_recovery: RecoveryRecord::read(&shared.layout),
        set_aside,
    }
}
