//! Capture submissions enter the same bounded SQL worker as actions and policy changes.
use super::HistoryBackend;
use crate::{
    capture::{CaptureSink, IngestError},
    selection::read_selection,
};
use std::{
    fs::File,
    io::{Read, Seek},
};

impl CaptureSink for HistoryBackend {
    fn ready(&self, max_bytes: u64) -> Result<(), String> {
        self.ensure_running().map_err(|error| error.to_string())?;
        let policy = self
            .store()
            .and_then(|store| store.policy())
            .map_err(|error| error.to_string())?;
        // Settings opens admission only after the capture barrier is ready.
        if policy.max_entry_bytes != max_bytes {
            return Err("Capture limit does not match the history policy".into());
        }
        Ok(())
    }
    fn set_admission(&self, enabled: bool) -> Result<(), String> {
        if enabled {
            self.ensure_running().map_err(|error| error.to_string())?;
        }
        let store = self.store().map_err(|error| error.to_string())?;
        let mut policy = store.policy().map_err(|error| error.to_string())?;
        policy.admission = enabled;
        store
            .apply_policy(policy)
            .map_err(|error| error.to_string())
    }
    /// Storage errors keep their certainty (see `BackendError::is_uncertain`);
    /// local failures before submission are definite: nothing was written.
    fn ingest(&self, mime: &str, mut file: &File) -> Result<(), IngestError> {
        let dropped = |message: &str| IngestError::Dropped(message.into());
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
        let size = file
            .metadata()
            .map_err(|_| dropped("Could not inspect captured bytes"))?
            .len();
        if size == 0 || size > policy.max_entry_bytes {
            return Ok(());
        }
        file.rewind()
            .map_err(|_| dropped("Could not rewind captured bytes"))?;
        let bytes = read_selection(&mut file, size, policy.max_entry_bytes)
            .map_err(|_| dropped("Could not read captured bytes"))?;
        // Detect growth rather than persisting a prefix. Capture files are already bounded.
        let mut extra = [0];
        if bytes.len() as u64 != size
            || file
                .read(&mut extra)
                .map_err(|_| dropped("Could not inspect captured bytes"))?
                != 0
        {
            return Err(dropped("Captured bytes changed during admission"));
        }
        let mime = match mime {
            "UTF8_STRING" | "STRING" | "TEXT" => "text/plain",
            other => other,
        };
        match store.insert(mime, &bytes) {
            // The entry is committed. Only a poisoned (panicked) artifact lock
            // fails here, and every later capture would fail on it too.
            Ok(_) => self
                .artifact_registry()
                .and_then(|registry| registry.observe_selection(&bytes))
                .map_err(|error| IngestError::Uncertain(error.to_string())),
            Err(error) if error.is_uncertain() => Err(error.into()),
            Err(error) => {
                // Closing admission concurrently is normal during pause/wipe/shutdown.
                if !store.policy()?.admission {
                    Ok(())
                } else {
                    Err(error.into())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn capture_requires_admission_and_deduplicates() {
        let directory = tempfile::tempdir().unwrap();
        let store =
            crate::history_store::HistoryStore::open(&directory.path().join("history.db")).unwrap();
        let backend = HistoryBackend::from_store(store.clone());
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"capture").unwrap();
        backend.ingest("text/plain", &file).unwrap();
        let query = crate::backend::HistoryQuery {
            query: String::new(),
            generation: 1,
            offset: 0,
            limit: 100,
            collapse_self_echoes: true,
        };
        assert!(store.query(query.clone()).unwrap().entries.is_empty());
        let mut policy = store.policy().unwrap();
        policy.admission = true;
        store.apply_policy(policy).unwrap();
        backend.ingest("UTF8_STRING", &file).unwrap();
        backend.ingest("text/plain", &file).unwrap();
        assert_eq!(store.query(query).unwrap().entries.len(), 1);
    }

    fn capture_file(bytes: &[u8]) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        file
    }

    fn admitted_store(path: &std::path::Path, max_entries: u32) -> HistoryBackend {
        let store = crate::history_store::HistoryStore::open(path).unwrap();
        store
            .apply_policy(crate::history_store::StorePolicy {
                admission: true,
                max_entries,
                ..Default::default()
            })
            .unwrap();
        HistoryBackend::from_store(store)
    }

    #[test]
    fn rolled_back_insert_is_a_definite_drop_and_the_next_capture_is_stored() {
        let directory = tempfile::tempdir().unwrap();
        // A zero main capacity fails inside the insert transaction, which rolls back.
        let backend = admitted_store(&directory.path().join("history.db"), 0);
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
        let page = store
            .query(crate::backend::HistoryQuery {
                query: String::new(),
                generation: 1,
                offset: 0,
                limit: 10,
                collapse_self_echoes: true,
            })
            .unwrap();
        assert_eq!(page.entries.len(), 1);
        assert_eq!(page.entries[0].preview, "second");
    }

    #[test]
    fn closed_storage_is_a_definite_drop() {
        let directory = tempfile::tempdir().unwrap();
        let backend = admitted_store(&directory.path().join("history.db"), 10);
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
        let backend = admitted_store(&path, 10);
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
