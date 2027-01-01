use std::{fs, path::Path, time::Duration};

use tokio::{sync::watch, time::timeout};
use update_api::overview::UpdateState;
use update_worker::job::{Job, Outcome, Phase, Status};

use super::{
    HistoryMonitor,
    manual_tests::{publish as publish_manual, report},
    monitor, read_state,
};
use crate::{Config, notification::tests::Shown, state::StateStore};

fn publish(directory: &Path, phase: Phase) {
    let (_held, mut job) = Status::start(directory, &Job::CheckOnly).unwrap().unwrap();
    job.phase(phase).unwrap();
    job.finish_report(Outcome::code(0)).unwrap();
}

#[test]
fn what_cannot_be_read_is_said_and_a_folder_that_is_not_there_is_no_error() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("updates");
    let state = read_state(&directory);
    assert!(!state.available && state.error.is_none());
    assert_eq!(state.state_directory, directory.to_str().unwrap());
    fs::create_dir(&directory).unwrap();
    let state = read_state(&directory);
    assert!(state.available && state.jobs.is_empty() && state.error.is_none());
    fs::write(directory.join(shelllist_update_store::FILE_NAME), b"broken").unwrap();
    let state = read_state(&directory);
    assert!(state.available && state.error.is_some());
}

async fn next_state(
    states: &mut watch::Receiver<UpdateState>,
    fits: impl Fn(&UpdateState) -> bool,
) -> UpdateState {
    let found = timeout(Duration::from_secs(10), states.wait_for(|it| fits(it))).await;
    found
        .expect("the monitor tells no such state")
        .unwrap()
        .clone()
}

#[tokio::test]
async fn history_invalidation_observes_catalog_errors_and_recovery_without_desktop_delivery() {
    let root = tempfile::tempdir().unwrap();
    let config = Config {
        rebuild_dir: Some(root.path().into()),
        ..crate::tests::config(root.path())
    };
    let mut monitor = HistoryMonitor::default();
    let store = StateStore::default();
    store.publish(UpdateState::default());
    let mut states = store.subscribe();
    let mut told = async || {
        monitor.refresh(&store, &config).await.unwrap();
        let told = states.has_changed().unwrap();
        states.mark_unchanged();
        told
    };
    assert!(told().await);
    assert!(!told().await);
    for contents in ["broken", "{}"] {
        fs::write(root.path().join("history.jsonl"), contents).unwrap();
        assert!(told().await, "{contents}");
    }
    publish_manual(root.path(), &[report(root.path(), 1, 0, true)]);
    assert!(told().await);
    assert!(!told().await);
}

/// The real loop, with the real worker on the other side.
#[tokio::test]
async fn monitor_follows_creation_replacement_removal_and_later_writes() {
    let root = tempfile::tempdir().unwrap();
    let config = crate::tests::config(root.path());
    let directory = config.state_dir.clone();
    let store = std::sync::Arc::new(StateStore::default());
    let mut states = store.subscribe();
    let task = tokio::spawn({
        let store = std::sync::Arc::clone(&store);
        async move { monitor(&store, &config, Shown::default().service()).await }
    });
    let phase = |wanted: Phase| {
        move |it: &UpdateState| it.jobs.first().is_some_and(|job| job.phase == Some(wanted))
    };
    next_state(&mut states, |it| it.history != 0 && !it.available).await;
    publish(&directory, Phase::Ready);
    let first = next_state(&mut states, phase(Phase::Ready)).await;
    assert!(first.available);

    let replacement = root.path().join("replacement");
    publish(&replacement, Phase::Queued);
    fs::rename(&directory, root.path().join("retired")).unwrap();
    fs::rename(&replacement, &directory).unwrap();
    next_state(&mut states, phase(Phase::Queued)).await;
    // What is written later must arrive through the new inode's watch.
    publish(&directory, Phase::Staged);
    let later = next_state(&mut states, phase(Phase::Staged)).await;
    assert!(later.history > first.history, "the history is another one");

    fs::remove_dir_all(&directory).unwrap();
    next_state(&mut states, |it| !it.available).await;
    publish(&directory, Phase::Current);
    next_state(&mut states, phase(Phase::Current)).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}
