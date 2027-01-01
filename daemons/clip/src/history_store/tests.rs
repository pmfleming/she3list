use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

impl HistoryStore {
    /// Keep the storage thread busy until the answer is dropped.
    pub(crate) fn hold(&self) -> mpsc::Sender<()> {
        let (release, wait) = mpsc::channel::<()>();
        let (entered, begun) = mpsc::channel();
        let store = self.clone();
        thread::spawn(move || {
            let _ = store.call(move |_| {
                entered.send(()).unwrap();
                let _ = wait.recv();
                Ok(())
            });
        });
        begun.recv().unwrap();
        release
    }
    /// The same with a full queue, so that everything else is refused meanwhile.
    pub(crate) fn refuse(&self) -> mpsc::Sender<()> {
        let held = self.hold();
        let state = self.inner.submission.lock().unwrap();
        let sender = state.sender.as_ref().unwrap();
        while sender.try_send(Box::new(|_| {})).is_ok() {}
        held
    }
}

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
    // To stop recording, and with it a wipe, is not refused because there is much to do.
    let patient = s.clone();
    let policy = thread::spawn(move || patient.policy());
    thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(s.inner.submission.lock().unwrap().bytes, 0);
    let shutdown_store = s.clone();
    let shutdown = thread::spawn(move || shutdown_store.shutdown());
    release.send(()).unwrap();
    policy.join().unwrap().unwrap();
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
        db.blocked = Some("made-up reason".into());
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

/// A panic of the engine is not the end of the storage thread, or everyone who asks would be
/// told nothing, or wait for ever.
#[test]
fn a_panic_fences_the_storage_and_every_refusal_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    let mut policy = s.policy().unwrap();
    policy.admission = true;
    s.apply_policy(policy).unwrap();
    s.insert("text/plain", b"made-up").unwrap();
    let mut changes = s.subscribe_changes();
    changes.mark_unchanged();
    let failed = s.call(|_| -> BackendResult<()> { panic!("made-up panic") });
    // Whoever watches the history learns of it.
    assert!(changes.has_changed().unwrap());
    let search = s
        .search("made", false)
        .and_then(|it| {
            futures_lite::future::block_on(it.found(1));
            s.search_page(&it, 0, 1)
        })
        .map(drop);
    for refused in [
        failed,
        s.revision().map(drop),
        s.policy().map(drop),
        s.insert("text/plain", b"later").map(drop),
        s.wipe().map(drop),
        search,
    ] {
        let refused = refused.unwrap_err();
        assert!(refused.is_uncertain(), "{refused}");
        assert!(refused.to_string().contains("made-up panic"), "{refused}");
    }
    assert!(s.shutdown().is_err());
    drop(s);
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    assert_eq!(s.revision().unwrap(), 2);
    s.shutdown().unwrap();
}

/// What the file says of its limits is no number that the store would take. That is no reason
/// to refuse the history, nor to go on with limits that nothing can be done with.
#[test]
fn limits_out_of_range_count_as_lost_when_the_history_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    // As the file has them: 5000 entries, 977 favorites, 16 MiB for each.
    let stored = [0x13, 0x88, 0x03, 0xd1, 1, 0, 0, 0];
    for [entries, favorites, each] in [[0xff_ff, 977, 1], [5000, 0x7f_ff, 1], [5000, 977, 0x7f]] {
        let _ = std::fs::remove_file(&path);
        let s = HistoryStore::open(&path).unwrap();
        s.apply_policy(StorePolicy {
            admission: true,
            max_entries: 5000,
            max_favorites: 977,
            ..StorePolicy::default()
        })
        .unwrap();
        s.insert("text/plain", b"made-up").unwrap();
        s.shutdown().unwrap();
        drop(s);
        let mut bytes = std::fs::read(&path).unwrap();
        let at = bytes.windows(8).position(|it| it == stored).unwrap();
        let [entries, favorites, each] = [entries, favorites, each].map(u16::to_be_bytes);
        let wrong = [&entries[..], &favorites[..], &each[1..]].concat();
        bytes[at..at + 5].copy_from_slice(&wrong);
        std::fs::write(&path, &bytes).unwrap();
        let s = HistoryStore::open(&path).unwrap();
        let limits = s.policy().unwrap();
        assert_eq!(limits, StorePolicy::default());
        // They hold, and they can be set.
        s.apply_policy(StorePolicy {
            admission: true,
            ..limits
        })
        .unwrap();
        s.insert("text/plain", b"made-up too").unwrap();
        assert_eq!(s.held().unwrap(), (2, 0));
        s.shutdown().unwrap();
    }
}

/// Or a wipe that was killed would never be finished once its history was moved aside.
#[test]
fn a_reset_leaves_the_mark_of_an_unfinished_wipe() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let s = HistoryStore::open(&path).unwrap();
    assert_eq!(s.unfinished().unwrap(), None);
    s.wipe().unwrap();
    s.shutdown().unwrap();
    drop(s);
    HistoryStore::reset(&path).unwrap().unwrap();
    let s = HistoryStore::open(&path).unwrap();
    for (left, word) in [
        (Unfinished::Clear, None),
        (Unfinished::Skip, Some("skip\n")),
        (Unfinished::Skip, Some("what nobody knows")),
    ] {
        if let Some(word) = word {
            std::fs::write(dir.path().join("history.db-wiping"), word).unwrap();
        }
        assert_eq!(s.unfinished().unwrap(), Some(left));
    }
    s.shutdown().unwrap();
}

/// The engine may quote what it was working on.
#[test]
fn what_a_panic_quotes_goes_neither_into_a_refusal_nor_into_the_log() {
    const ALONE: &str = "CLIP_TEST_PANIC";
    if std::env::var_os(ALONE).is_none() {
        let test = thread::current().name().unwrap().to_owned();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let [said, logged] =
            [output.stdout, output.stderr].map(|it| String::from_utf8(it).unwrap());
        assert!(output.status.success(), "{said}{logged}");
        assert!(logged.contains("clipboard-storage"), "{logged}");
        assert!(logged.contains("tests.rs:"), "{logged}");
        assert!(!logged.contains("made-up content"), "{logged}");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = HistoryStore::open(&dir.path().join("history.db")).unwrap();
    let quoted = "made-up content ".repeat(1000);
    let refused = s.call(move |_| -> BackendResult<()> { panic!("cannot split {quoted:?}") });
    for refused in [refused, s.revision().map(drop)] {
        let refused = refused.unwrap_err().to_string();
        assert!(!refused.contains("made-up content"), "{refused}");
        assert!(refused.contains("tests.rs:"), "{refused}");
        assert!(refused.len() < 500, "{refused}");
    }
    assert!(s.shutdown().is_err());
}
