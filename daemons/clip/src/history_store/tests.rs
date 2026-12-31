use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn reservations_bound_bytes_before_payload_copy_and_release_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    let first = s.reserve(QUEUE_BYTE_BUDGET / 2).unwrap();
    let second = s.reserve(QUEUE_BYTE_BUDGET / 2).unwrap();
    assert!(s.reserve(1).is_err());
    drop(first);
    let third = s.reserve(QUEUE_BYTE_BUDGET / 2).unwrap();
    drop((second, third));
    assert_eq!(s.inner.submission.lock().unwrap().bytes, 0);
    assert!(s.reserve(QUEUE_BYTE_BUDGET + 1).is_err());
}

#[test]
fn queue_capacity_is_enforced_and_shutdown_drains_all_accepted_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    let (started, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let worker_store = s.clone();
    let blocked = thread::spawn(move || {
        worker_store.call(move |_| {
            started.send(()).unwrap();
            wait.recv().unwrap();
            Ok(())
        })
    });
    ready.recv().unwrap();
    let completed = Arc::new(AtomicUsize::new(0));
    {
        let submission = s.inner.submission.lock().unwrap();
        for _ in 0..QUEUE_CAPACITY {
            let completed = completed.clone();
            assert!(
                submission
                    .sender
                    .as_ref()
                    .unwrap()
                    .try_send(Box::new(move |_| {
                        completed.fetch_add(1, Ordering::SeqCst);
                    }))
                    .is_ok()
            );
        }
    }
    assert!(s.revision().is_err());
    assert_eq!(s.inner.submission.lock().unwrap().bytes, 0);
    let shutdown_store = s.clone();
    let shutdown = thread::spawn(move || shutdown_store.shutdown());
    release.send(()).unwrap();
    blocked.join().unwrap().unwrap();
    shutdown.join().unwrap().unwrap();
    assert_eq!(completed.load(Ordering::SeqCst), QUEUE_CAPACITY);
    assert!(s.revision().is_err());
    s.shutdown().unwrap();
    HistoryStore::open(&dir.path().join("history.db"))
        .unwrap()
        .shutdown()
        .unwrap();
}

#[test]
fn fenced_worker_shutdown_failure_is_latched_for_every_clone() {
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    s.call(|db| {
        db.blocked = true;
        Ok(())
    })
    .unwrap();
    assert!(s.revision().is_err());
    let first = s.shutdown().unwrap_err();
    let next = s.clone().shutdown().unwrap_err();
    assert_eq!(first.kind, next.kind);
    assert_eq!(first.to_string(), next.to_string());
}

#[test]
fn writes_and_shutdown_signal_changes_but_reads_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    let mut changes = s.subscribe_changes();
    s.query(HistoryQuery {
        query: "x".into(),
        generation: 0,
        offset: 0,
        limit: 1,
        collapse_self_echoes: false,
    })
    .unwrap();
    s.revision().unwrap();
    assert!(!changes.has_changed().unwrap());
    let mut policy = s.policy().unwrap();
    policy.admission = true;
    s.apply_policy(policy).unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    s.insert("text/plain", b"hello").unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    // A rejected write is still an attempt: observers re-read and see no change.
    assert!(s.favorite("missing", 1, true).is_err());
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    s.shutdown().unwrap();
    assert!(changes.has_changed().unwrap());
}

/// Another process has the database open when the storage thread wants it back. That is no
/// reason to stop for good: nothing was being written.
#[test]
fn a_file_that_someone_holds_for_a_while_is_opened_again_at_the_next_use() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("history.db");
    let s = HistoryStore::open(&path).unwrap();
    s.apply_policy(StorePolicy {
        admission: true,
        ..StorePolicy::default()
    })
    .unwrap();
    s.insert("text/plain", b"made-up kept").unwrap();
    let gone = s.insert("text/plain", b"made-up gone").unwrap();
    let gone = EntryTarget {
        opaque_id: gone.id,
        expected_revision: gone.revision,
    };
    let other = Arc::new(Mutex::new(None));
    let held = other.clone();
    s.call(move |db| {
        db.remove_many(&[gone])?;
        db.before_the_lock(move |path| *held.lock().unwrap() = Some(erase::Holder::of(path)));
        db.erase();
        Ok(())
    })
    .unwrap();
    // The answer says that it did not happen, not that nobody knows.
    let refused = s.insert("text/plain", b"made-up refused").unwrap_err();
    assert!(!refused.is_uncertain(), "{refused}");
    assert!(s.wipe().is_err_and(|error| !error.is_uncertain()));
    drop(other.lock().unwrap().take());
    s.insert("text/plain", b"made-up later").unwrap();
    // What could not be erased then is still to come.
    let erasures = s.erasures().unwrap();
    assert_eq!(erasures.refused, 1);
    assert!(erasures.waiting || erasures.finished == 1);
    let all = s.query(HistoryQuery {
        query: String::new(),
        generation: 0,
        offset: 0,
        limit: 9,
        collapse_self_echoes: false,
    });
    let all = all.unwrap().entries;
    let texts: Vec<_> = all.iter().map(|it| it.preview.as_str()).collect();
    assert_eq!(texts, ["made-up later", "made-up kept"]);
    s.shutdown().unwrap();
}
