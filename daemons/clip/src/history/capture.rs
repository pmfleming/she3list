//! Capture submissions enter the same bounded SQL worker as actions and policy changes.
use super::HistoryBackend;
use crate::{
    capture::{CaptureSink, IngestError},
    selection::read_selection,
};
use std::{
    fs::File,
    io::{Read, Seek},
    sync::atomic::Ordering,
};

impl CaptureSink for HistoryBackend {
    fn ready(&self, max_bytes: u64) -> Result<(), String> {
        let policy = self
            .ensure_running()
            .and_then(|()| self.store()?.policy())
            .map_err(|error| error.to_string())?;
        // Settings opens admission only after the capture barrier is ready.
        if policy.max_entry_bytes != max_bytes {
            return Err("Capture limit does not match the history policy".into());
        }
        Ok(())
    }
    fn set_admission(&self, enabled: bool) -> Result<(), String> {
        let apply = || {
            if enabled {
                self.ensure_running()?;
            }
            let store = self.store()?;
            let mut policy = store.policy()?;
            policy.admission = enabled;
            store.apply_policy(policy)
        };
        apply().map(drop).map_err(|error| error.to_string())
    }
    fn skip_initial(&self) -> bool {
        self.uncleared.load(Ordering::SeqCst)
    }
    /// Storage errors keep their certainty (see `BackendError::is_uncertain`);
    /// local failures before submission are definite: nothing was written.
    fn ingest(&self, mime: &str, file: &File) -> Result<(), IngestError> {
        self.ensure_running()?;
        // Poisoned only by a panic mid-transaction: its outcome is unknown.
        let _transaction = self
            .transaction
            .lock()
            .map_err(|_| IngestError::Uncertain("History transaction unavailable".into()))?;
        let store = self.store()?;
        let policy = store.policy()?;
        if !policy.admission {
            return Ok(());
        }
        let Some(bytes) = read_capture(file, policy.max_entry_bytes)? else {
            return Ok(());
        };
        let mime = match mime {
            "UTF8_STRING" | "STRING" | "TEXT" => "text/plain",
            other => other,
        };
        match store.insert(mime, &bytes) {
            // The entry is committed. Only a poisoned (panicked) artifact lock
            // fails here, and every later capture would fail on it too.
            Ok(_) => {
                self.copied_since();
                self.artifact_registry()
                    .and_then(|registry| registry.observe_selection(&bytes))
                    .map_err(|error| IngestError::Uncertain(error.to_string()))
            }
            Err(error) if error.is_uncertain() => Err(error.into()),
            // Closing admission concurrently is normal during pause/wipe/shutdown.
            Err(_) if !store.policy()?.admission => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

/// The complete captured bytes; `None` when empty or over `limit`. Local read
/// failures are definite drops: nothing was written.
fn read_capture(mut file: &File, limit: u64) -> Result<Option<Vec<u8>>, IngestError> {
    let dropped = |message: &str| IngestError::Dropped(message.into());
    let size = file
        .metadata()
        .map_err(|_| dropped("Could not inspect captured bytes"))?
        .len();
    if size == 0 || size > limit {
        return Ok(None);
    }
    file.rewind()
        .map_err(|_| dropped("Could not rewind captured bytes"))?;
    let bytes = read_selection(&mut file, size, limit)
        .map_err(|_| dropped("Could not read captured bytes"))?;
    // Detect growth rather than persisting a prefix. Capture files are already bounded.
    if bytes.len() as u64 != size
        || file
            .read(&mut [0])
            .map_err(|_| dropped("Could not inspect captured bytes"))?
            != 0
    {
        return Err(dropped("Captured bytes changed during admission"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_store::{HistoryStore, StorePolicy};
    use std::io::Write;

    fn capture_file(bytes: &[u8]) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    fn store(path: &std::path::Path, admission: bool, max_entries: u32) -> HistoryBackend {
        let store = HistoryStore::open(path).unwrap();
        store
            .apply_policy(StorePolicy {
                admission,
                max_entries,
                ..Default::default()
            })
            .unwrap();
        HistoryBackend::from_store(store)
    }

    fn previews(backend: &HistoryBackend) -> Vec<String> {
        let query = crate::backend::HistoryQuery {
            query: String::new(),
            generation: 1,
            offset: 0,
            limit: 100,
            collapse_self_echoes: true,
        };
        let page = backend.store().unwrap().query(query).unwrap();
        page.entries
            .into_iter()
            .map(|entry| entry.preview)
            .collect()
    }

    #[test]
    fn capture_requires_admission_and_deduplicates() {
        let directory = tempfile::tempdir().unwrap();
        let backend = store(&directory.path().join("history.db"), false, 10);
        let file = capture_file(b"capture");
        backend.ingest("text/plain", &file).unwrap();
        assert!(previews(&backend).is_empty());
        backend.set_admission(true).unwrap();
        backend.ingest("UTF8_STRING", &file).unwrap();
        backend.ingest("text/plain", &file).unwrap();
        assert_eq!(previews(&backend), ["capture"]);
    }

    #[test]
    fn rolled_back_insert_is_a_definite_drop_and_the_next_capture_is_stored() {
        let directory = tempfile::tempdir().unwrap();
        // A zero main capacity fails inside the insert transaction, which rolls back.
        let backend = store(&directory.path().join("history.db"), true, 0);
        let store = backend.store().unwrap();
        let revision = store.revision().unwrap();
        let error = backend
            .ingest("text/plain", &capture_file(b"first"))
            .unwrap_err();
        assert!(matches!(error, IngestError::Dropped(_)), "{error:?}");
        assert_eq!(store.revision().unwrap(), revision);
        let mut policy = store.policy().unwrap();
        policy.max_entries = 10;
        store.apply_policy(policy).unwrap();
        backend
            .ingest("text/plain", &capture_file(b"second"))
            .unwrap();
        assert_eq!(previews(&backend), ["second"]);
    }

    #[test]
    fn closed_storage_is_a_definite_drop() {
        let directory = tempfile::tempdir().unwrap();
        let backend = store(&directory.path().join("history.db"), true, 10);
        backend.store().unwrap().shutdown().unwrap();
        let error = backend
            .ingest("text/plain", &capture_file(b"late"))
            .unwrap_err();
        assert!(matches!(error, IngestError::Dropped(_)), "{error:?}");
    }

    #[test]
    fn uncertain_commit_and_the_fence_after_it_are_uncertain() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        let backend = store(&path, true, 10);
        // The commit lands, then sidecar protection fails: outcome unknown.
        std::os::unix::fs::symlink("missing", directory.path().join("history.db-shm")).unwrap();
        for payload in [&b"first"[..], b"second"] {
            let error = backend
                .ingest("text/plain", &capture_file(payload))
                .unwrap_err();
            assert!(matches!(error, IngestError::Uncertain(_)), "{error:?}");
        }
    }
}
