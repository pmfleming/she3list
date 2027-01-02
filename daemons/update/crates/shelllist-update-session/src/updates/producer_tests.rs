//! Here the real worker writes and the real daemon reads. Nothing of root is started, and no
//! folder of the system is read or written.
use super::{history, jobs};
use shelllist_update_store::public::Ledger;
use std::path::{Path, PathBuf};
use update_api::{params::HistoryParams, refusals::NoHistory};
use update_worker::job::{Job, Outcome, Phase, Status};

fn publish(root: &Path, phase: Phase, code: i32) {
    let (_held, mut status) = Status::start(root, &Job::CheckOnly).unwrap().unwrap();
    status.phase(phase).unwrap();
    status.finish_report(Outcome::code(code)).unwrap();
}

#[tokio::test]
async fn history_reads_real_producer_runs_and_rejects_a_cursor_after_new_publication() {
    let root = tempfile::tempdir().unwrap();
    for phase in [Phase::Staged, Phase::Current] {
        publish(root.path(), phase, 0);
    }
    let config = crate::Config {
        state_dir: root.path().into(),
        ..crate::tests::config(root.path())
    };
    let asked = |cursor: Option<String>| HistoryParams {
        limit: Some(1),
        cursor,
        ..Default::default()
    };
    let page = history::query(&config, asked(None)).await.unwrap();
    assert_eq!(page.error, None);
    assert_eq!(page.total, 2);
    assert_eq!(page.entries[0].outcome, super::Outcome::Current);
    let next = history::query(&config, asked(page.cursor)).await.unwrap();
    assert_eq!(next.entries[0].outcome, super::Outcome::Staged);
    publish(root.path(), Phase::Current, 1);
    // As long as the daemon remembers that history, it goes on with it. What it has never
    // given out is refused.
    let foreign = format!("{}:1", "0".repeat(32));
    let error = history::query(&config, asked(Some(foreign))).await;
    let refused = shelllist_daemon_tokio::frames::refusal::<NoHistory>(error.unwrap_err());
    let changed = shelllist_daemon_core::socket::Refused::Said(NoHistory::Changed);
    assert_eq!(refused, changed);
    let fresh = history::query(&config, asked(None)).await.unwrap();
    assert_eq!(fresh.entries[0].outcome, super::Outcome::Failed);
}

#[test]
fn worker_crash_child() {
    let Some(root) = std::env::var_os("UPDATE_WORKER_CRASH_TEST") else {
        return;
    };
    let root = PathBuf::from(root);
    match std::env::var("UPDATE_WORKER_CRASH_STAGE").unwrap().as_str() {
        "before" => {
            let _unpublished = Status::new(root.join("jobs/system.json"), &Job::CheckOnly).unwrap();
        }
        "running" => {
            let (_lock, mut status) = Status::start(&root, &Job::CheckOnly).unwrap().unwrap();
            status.phase(Phase::Building).unwrap();
            // exit skips destructors: the real process identity becomes stale.
            std::process::exit(23);
        }
        _ => panic!("invalid crash stage"),
    }
    std::process::exit(23);
}

#[test]
fn crash_before_publication_preserves_old_record_and_after_publication_marks_interrupted() {
    let root = tempfile::tempdir().unwrap();
    publish(root.path(), Phase::Current, 0);
    let (old, _) = jobs::read(&Ledger::of(root.path())).unwrap();
    assert_eq!(old[0].status, super::JobState::Completed);
    for stage in ["before", "running"] {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "updates::producer_tests::worker_crash_child",
                "--nocapture",
            ])
            .env("UPDATE_WORKER_CRASH_TEST", root.path())
            .env("UPDATE_WORKER_CRASH_STAGE", stage)
            .status()
            .unwrap();
        assert_eq!(result.code(), Some(23));
        let (now, error) = jobs::read(&Ledger::of(root.path())).unwrap();
        assert_eq!(error, None);
        match stage {
            "before" => assert_eq!(now, old),
            _ => assert_eq!(now[0].status, super::JobState::Interrupted),
        }
    }
}
