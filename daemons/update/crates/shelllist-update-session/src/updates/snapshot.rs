//! Monitor-published catalog snapshot shared by history, log and overview reads.
//!
//! Every request used to reload the complete catalog (up to 1,000 runs) through
//! the privileged observation socket, a fresh root process per read. The
//! monitor already loads the catalog whenever published observations change, so
//! readers reuse that copy. Only the monitor publishes; without a recent monitor
//! snapshot for the same sources, readers load directly, exactly as before.
use super::catalog::Catalog;
use shelllist_update_store::public::Ledger;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// The monitor invalidates on every observed change and reconciles at least
/// this often, so an older snapshot means it stopped observing.
const MAX_AGE: Duration = super::watch::RECONCILE_INTERVAL.saturating_add(Duration::from_secs(30));
/// Production has one monitor; the bound only matters for tests and fixtures.
const MAX_SOURCES: usize = 4;

type Sources = (PathBuf, Option<PathBuf>);
struct Snapshot {
    sources: Sources,
    at: Instant,
    catalog: Arc<Catalog>,
}

static CURRENT: Mutex<Vec<Snapshot>> = Mutex::new(Vec::new());

fn current() -> std::sync::MutexGuard<'static, Vec<Snapshot>> {
    // Every update replaces whole entries; a poisoned lock holds no partial state.
    CURRENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn key(root: &Path, manual: Option<&Path>) -> Sources {
    (root.to_owned(), manual.map(Path::to_owned))
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The monitor saw a change: drop the snapshot before re-reading so no reader
/// can be served a catalog older than the observed change.
pub(super) fn invalidate(root: &Path, manual: Option<&Path>) {
    let sources = key(root, manual);
    current().retain(|s| s.sources != sources);
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Changes on every monitor wake; derived caches must not outlive it.
pub(super) fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// The same, unless it was read before the last change that somebody has seen.
pub(super) fn publish_if(
    generation: u64,
    root: &Path,
    manual: Option<&Path>,
    catalog: Arc<Catalog>,
) {
    if generation == self::generation() {
        publish(root, manual, catalog);
    }
}

fn publish(root: &Path, manual: Option<&Path>, catalog: Arc<Catalog>) {
    let sources = key(root, manual);
    let mut current = current();
    current.retain(|s| s.sources != sources);
    if current.len() >= MAX_SOURCES {
        current.remove(0);
    }
    current.push(Snapshot {
        sources,
        at: Instant::now(),
        catalog,
    });
}

fn recent(root: &Path, manual: Option<&Path>, now: Instant) -> Option<Arc<Catalog>> {
    let sources = key(root, manual);
    current()
        .iter()
        .find(|s| s.sources == sources && now.saturating_duration_since(s.at) < MAX_AGE)
        .map(|s| Arc::clone(&s.catalog))
}

/// Catalog versions recently served to history pages, keyed by content hash,
/// so a client can finish paging the version it started on. Bounded in count
/// and age: a catalog is at most ~1.5 MiB in memory.
const PIN_LIMIT: usize = 4;
const PIN_AGE: Duration = Duration::from_secs(10 * 60);
static PINNED: Mutex<Vec<(u64, Instant, Arc<Catalog>)>> = Mutex::new(Vec::new());

fn pins() -> std::sync::MutexGuard<'static, Vec<(u64, Instant, Arc<Catalog>)>> {
    PINNED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn pin(hash: u64, catalog: Arc<Catalog>) {
    let now = Instant::now();
    let mut pins = pins();
    pins.retain(|(seen, at, _)| *seen != hash && now.saturating_duration_since(*at) < PIN_AGE);
    if pins.len() >= PIN_LIMIT {
        pins.remove(0);
    }
    pins.push((hash, now, catalog));
}

pub(super) fn pinned(hash: u64) -> Option<Arc<Catalog>> {
    let now = Instant::now();
    pins()
        .iter()
        .find(|(seen, at, _)| *seen == hash && now.saturating_duration_since(*at) < PIN_AGE)
        .map(|(_, _, catalog)| Arc::clone(catalog))
}

/// Blocking: call from the bounded reader pool.
pub(super) fn catalog(ledger: &Ledger, manual: Option<&Path>) -> Arc<Catalog> {
    let root = ledger.directory();
    if let Some(catalog) = recent(root, manual, Instant::now()) {
        return catalog;
    }
    tracing::debug!(root = %root.display(), "update catalog snapshot unavailable; loading directly");
    Arc::new(super::history::load_catalog(ledger, manual))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_reuse_only_recent_snapshots_of_the_same_sources() {
        let root = Path::new("/snapshot-test/root");
        let manual = Some(Path::new("/snapshot-test/manual"));
        let published = Arc::new(Catalog {
            available: true,
            ..Default::default()
        });
        publish(root, manual, Arc::clone(&published));
        let now = Instant::now();
        assert!(Arc::ptr_eq(&recent(root, manual, now).unwrap(), &published));
        assert!(recent(root, None, now).is_none(), "different manual source");
        assert!(recent(Path::new("/other"), manual, now).is_none());
        assert!(
            recent(root, manual, now + MAX_AGE).is_none(),
            "monitor stalled"
        );
        invalidate(root, manual);
        assert!(recent(root, manual, now).is_none());
        // Without a snapshot the reader loads directly (absent sources: empty).
        assert!(!catalog(&Ledger::of(root), manual).available);
    }
}
