use super::{FILE_NAME, JobState, Path, PathBuf, PermissionsExt, RunRecord, Store, block_on, fs};
use shelllist_update_status::{HISTORY_DAYS, Lane, Phase};

#[test]
fn subprocess_writer() {
    let Some(path) = std::env::var_os("UPDATE_STORE_TEST_PATH") else {
        return;
    };
    let store = Store::open(Path::new(&path), true, false).unwrap();
    let mode = std::env::var("UPDATE_STORE_TEST_MODE").unwrap();
    if mode == "before" {
        block_on(store.connection.execute("BEGIN IMMEDIATE", ())).unwrap();
        store.put_run(&record("uncommitted")).unwrap();
    } else {
        store.publish(&record(&mode)).unwrap();
    }
    // Skip destructors and checkpoint: exercise recovery from the committed WAL.
    std::process::exit(77);
}

#[test]
fn process_death_and_concurrent_writers_preserve_committed_runs() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    let spawn = |mode: &str| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::subprocess_writer"])
            .env("UPDATE_STORE_TEST_PATH", &path)
            .env("UPDATE_STORE_TEST_MODE", mode)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut first = spawn("one");
    let mut second = spawn("two");
    assert_eq!(first.wait().unwrap().code(), Some(77));
    assert_eq!(second.wait().unwrap().code(), Some(77));
    assert_eq!(spawn("before").wait().unwrap().code(), Some(77));
    let store = Store::open(&path, false, false).unwrap();
    let ids: Vec<_> = store
        .runs()
        .unwrap()
        .into_iter()
        .map(|r| r.job.id)
        .collect();
    assert_eq!(ids, ["two", "one"]);
}

fn record(id: &str) -> RunRecord {
    let mut run = update_api::examples::run();
    (run.lane, run.components) = (Lane::System, Vec::new());
    (run.job.id, run.job.phase, run.job.error) = (id.into(), Phase::Staged, None);
    (run.job.started_at, run.job.finished_at) = (1, Some(2));
    run
}

/// Toggle write access to the directory and the database/WAL/shared-memory files.
fn read_only(directory: &Path, database: &Path, read_only: bool) {
    let (directory_mode, file_mode) = if read_only {
        (0o555, 0o444)
    } else {
        (0o755, 0o644)
    };
    fs::set_permissions(directory, fs::Permissions::from_mode(directory_mode)).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let path = PathBuf::from(format!("{}{suffix}", database.display()));
        if path.exists() {
            fs::set_permissions(path, fs::Permissions::from_mode(file_mode)).unwrap();
        }
    }
}

#[test]
fn same_owner_reader_sees_committed_wal_without_database_write_access() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    let writer = Store::open(&path, true, true).unwrap();
    writer.publish(&record("one")).unwrap();
    // Keep the writer alive so the observation requires reading its committed WAL.
    // The owner still needs a writable -tshm. Cross-UID coverage is in public/tests.rs.
    read_only(root.path(), &path, true);
    let reader = Store::open(&path, false, true).unwrap();
    assert_eq!(reader.runs().unwrap()[0].job.id, "one");
    assert!(reader.publish(&record("forbidden")).is_err());
    drop(reader);
    read_only(root.path(), &path, false);
}

#[test]
fn transaction_failure_does_not_publish_partial_replacement() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    let store = Store::open(&path, true, false).unwrap();
    store
        .replace("releases", &[("one".into(), "old".into())])
        .unwrap();
    assert!(
        store
            .replace(
                "releases",
                &[
                    ("two".into(), "new".into()),
                    ("bad".into(), "x".repeat(512 * 1024 + 1))
                ]
            )
            .is_err()
    );
    assert_eq!(
        store.observations("releases").unwrap(),
        vec![("one".into(), "old".into())]
    );
}

#[test]
fn full_database_preserves_the_previous_committed_observation() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join(FILE_NAME), true, false).unwrap();
    store
        .replace("releases", &[("one".into(), "old".into())])
        .unwrap();
    let pages = store.integer("PRAGMA page_count").unwrap();
    assert_eq!(
        store
            .integer(&format!("PRAGMA max_page_count={pages}"))
            .unwrap(),
        pages
    );
    assert!(
        store
            .replace("releases", &[("one".into(), "x".repeat(256 * 1024))])
            .is_err()
    );
    assert_eq!(
        store.observations("releases").unwrap(),
        [("one".into(), "old".into())]
    );
}

#[test]
fn retention_caps_terminal_runs_but_preserves_live_processes() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join(FILE_NAME), true, false).unwrap();
    let now = HISTORY_DAYS * 86400 + 2000;
    store
        .transaction(|| {
            for i in 0..1002 {
                let mut run = record(&format!("run-{i}"));
                run.job.started_at = now - 1000 - i;
                run.job.finished_at = Some(now - 1000 - i);
                store.put_run(&run)?;
            }
            // A newer flood of clean no-change checks must not evict them.
            for i in 0..120 {
                let mut run = record(&format!("check-{i}"));
                run.job.phase = Phase::Current;
                run.job.started_at = now - i;
                run.job.finished_at = Some(now - i);
                store.put_run(&run)?;
            }
            for id in ["alive", "abandoned"] {
                let mut run = record(id);
                run.job.status = JobState::Running;
                run.job.finished_at = None;
                store.put_run(&run)?;
            }
            Ok(())
        })
        .unwrap();
    store.prune(now, |job| job.id == "alive").unwrap();
    let runs = store.runs().unwrap();
    use shelllist_update_status::{MEANINGFUL_LIMIT, ROUTINE_LIMIT};
    let count = |prefix: &str| runs.iter().filter(|r| r.job.id.starts_with(prefix)).count();
    assert_eq!(count("run-"), MEANINGFUL_LIMIT);
    assert_eq!(
        count("check-"),
        ROUTINE_LIMIT + 1,
        "budget plus newest per lane"
    );
    assert!(runs.len() <= shelllist_update_status::HISTORY_LIMIT + 1);
    assert!(runs.iter().any(|r| r.job.id == "alive"));
    assert!(runs.iter().any(|r| r.job.id == "check-0"));
    let last = format!("run-{}", MEANINGFUL_LIMIT);
    assert!(
        !runs
            .iter()
            .any(|r| r.job.id == "abandoned" || r.job.id == last)
    );
}

#[test]
fn readers_do_not_create_and_unknown_schema_or_symlinks_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    assert!(Store::open(&path, false, false).is_err());
    assert_eq!(Store::read_namespace(&path, "jobs", false).unwrap(), None);
    assert!(!path.exists());
    let orphan = root.path().join(format!("{FILE_NAME}-wal"));
    fs::write(&orphan, b"recovery evidence").unwrap();
    assert!(Store::open(&path, true, false).is_err());
    assert!(!path.exists());
    assert_eq!(fs::read(&orphan).unwrap(), b"recovery evidence");
    fs::remove_file(orphan).unwrap();
    let store = Store::open(&path, true, false).unwrap();
    assert_eq!(Store::read_namespace(&path, "jobs", false).unwrap(), None);
    store.replace("jobs", &[]).unwrap();
    assert_eq!(
        Store::read_namespace(&path, "jobs", false).unwrap(),
        Some(vec![])
    );
    block_on(store.connection.execute("PRAGMA user_version=999", ())).unwrap();
    drop(store);
    assert!(Store::open(&path, true, false).is_err());
    assert!(Store::read_namespace(&path, "jobs", false).is_err());
    let link = root.path().join("link.db");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(Store::open(&link, false, false).is_err());
    assert!(Store::read_namespace(&link, "jobs", false).is_err());
    let blocked = root.path().join("not-a-directory");
    fs::write(&blocked, b"preserve traversal errors").unwrap();
    assert!(Store::read_namespace(&blocked.join(FILE_NAME), "jobs", false).is_err());
}

#[test]
fn turso_coordination_sidecar_is_private_and_rejects_substitution() {
    use std::os::unix::fs::MetadataExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    let sidecar = root.path().join(format!("{FILE_NAME}-tshm"));
    let store = Store::open(&path, true, false).unwrap();
    store.publish(&record("private")).unwrap();
    assert_eq!(fs::metadata(&sidecar).unwrap().mode() & 0o777, 0o600);
    drop(store);
    let saved = root.path().join("saved-coordination");
    fs::rename(&sidecar, &saved).unwrap();
    std::os::unix::fs::symlink(&saved, &sidecar).unwrap();
    assert!(Store::open(&path, false, false).is_err());
    assert!(Store::open(&path, true, false).is_err());
    assert_eq!(fs::metadata(saved).unwrap().mode() & 0o777, 0o600);
}

/// What another process leaves half done for a moment is not a broken database.
#[test]
fn an_opening_that_fails_for_a_moment_is_tried_again() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    fs::write(&path, b"").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let not_begun = Store::open(&path, false, false).err().unwrap();
    assert!(super::is_momentary(&not_begun), "{not_begun:#}");
    let attempts = |fail_until: u32, error: fn() -> anyhow::Error| {
        let mut attempts = 0;
        let done = super::opened(|| {
            attempts += 1;
            if attempts < fail_until {
                Err(error())
            } else {
                Ok(())
            }
        });
        (attempts, done.is_ok())
    };
    assert_eq!(attempts(3, || super::NotBegun.into()), (3, true));
    let for_ever = attempts(u32::MAX, || super::NotBegun.into());
    assert_eq!(for_ever, (super::ATTEMPTS, false));
    let refused = attempts(3, || anyhow::anyhow!("Untrusted"));
    assert_eq!(refused, (1, false), "no other failure is tried again");
}

/// Whose file it is and what is in it does not change by waiting.
#[test]
fn an_opening_that_is_refused_for_what_is_there_is_refused_at_once() {
    let fails = |path: &Path, write| {
        let error = Store::open(path, write, false).err().unwrap();
        assert!(!super::is_momentary(&error), "{error:#}");
        error.to_string()
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    fails(&path, false);
    let orphan = root.path().join(format!("{FILE_NAME}-wal"));
    fs::write(&orphan, b"").unwrap();
    assert!(fails(&path, true).contains("Orphaned"));
    fs::remove_file(orphan).unwrap();
    let store = Store::open(&path, true, false).unwrap();
    block_on(store.connection.execute("PRAGMA user_version=999", ())).unwrap();
    drop(store);
    assert!(fails(&path, false).contains("Unsupported"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(fails(&path, false).contains("Untrusted"));
}

/// One thread closes the ledger as the last one while another one of the same process opens it.
#[test]
fn it_can_be_opened_while_another_thread_closes_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(FILE_NAME);
    Store::open(&path, true, true).unwrap();
    let both = std::sync::Barrier::new(2);
    for round in 0..400 {
        let last = Store::open(&path, false, true).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                both.wait();
                drop(last);
            });
            both.wait();
            // Another moment of the closing each time.
            for _ in 0..(round % 100) * 50 {
                std::hint::spin_loop();
            }
            Store::open(&path, false, true).unwrap();
        });
    }
}

/// One that takes long to open or to close holds up nobody who wants another.
#[test]
fn two_different_ledgers_do_not_wait_for_each_other() {
    let root = tempfile::tempdir().unwrap();
    let [held, other] = ["held", "other"].map(|name| root.path().join(name).join(FILE_NAME));
    for path in [&held, &other] {
        fs::create_dir(path.parent().unwrap()).unwrap();
        Store::open(path, true, true).unwrap();
    }
    let turn = super::turn_of(&fs::File::open(&held).unwrap()).unwrap();
    let (says, said) = std::sync::mpsc::channel();
    let open = |path: PathBuf| {
        let says = says.clone();
        std::thread::spawn(move || says.send(Store::open(&path, false, true).map(drop)));
    };
    let being_opened = super::one_at_a_time(&turn);
    open(other);
    let soon = std::time::Duration::from_secs(5);
    said.recv_timeout(soon)
        .expect("it waited for the first")
        .unwrap();
    // The one that is being opened is waited for, until that is done.
    open(held);
    let shortly = std::time::Duration::from_millis(200);
    said.recv_timeout(shortly).unwrap_err();
    drop(being_opened);
    said.recv_timeout(soon).unwrap().unwrap();
}
