//! The door of the daemon: its socket, and what goes on beside it.
use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use shelllist_daemon_core::api::Daemon as _;
use shelllist_daemon_tokio::frames::{FrameLimits, FrameListener};

use crate::{Config, NotificationService, api::UpdateDaemon, state::StateStore, updates};

shelllist_daemon_tokio::serve_tables! {
    service: UpdateDaemon;
    daemon: update_api::UpdateDaemon;
    tables: [update_api::session];
}

/// Runs until `stop` is ready, or until its socket cannot be had.
pub async fn run(
    config: Config,
    notifications: NotificationService,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let runtime_dir = config.runtime_dir.clone();
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is required for the update socket")?;
    // First of all: a second daemon ends here, before it has told anybody anything.
    let listener = FrameListener::bind(&runtime_dir, update_api::UpdateDaemon::SOCKET).await?;
    let daemon = Arc::new(UpdateDaemon {
        config,
        state: StateStore::default(),
    });
    tracing::info!(socket = %listener.path().display(), "update-daemon started");
    let watched = Arc::clone(&daemon);
    let monitor = updates::monitor(&watched.state, &watched.config, notifications);
    tokio::select! {
        served = listener.serve(daemon, FrameLimits::default(), stop) => served,
        () = monitor => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shelllist_daemon_core::{
        BlockingCaller,
        socket::{Ended, Event},
    };
    use shelllist_daemon_tokio::frames::serve_connection;
    use std::{ops::ControlFlow, time::Duration};
    use update_api::{overview::UpdateState, session::Changed};

    /// It does not get old states one after the other, and it does not stay behind.
    #[tokio::test(flavor = "multi_thread")]
    async fn who_does_not_read_hears_that_something_was_missed_and_then_the_whole_state() {
        let root = tempfile::tempdir().unwrap();
        let daemon = Arc::new(UpdateDaemon {
            config: crate::tests::config(root.path()),
            state: StateStore::default(),
        });
        // More than a socket holds.
        let state = |number: usize| UpdateState {
            available: true,
            error: Some(format!("{number:05}{}", "x".repeat(30_000))),
            ..UpdateState::default()
        };
        daemon.state.publish(state(0));
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        theirs.set_nonblocking(true).unwrap();
        let theirs = tokio::net::UnixStream::from_std(theirs).unwrap();
        let limits = FrameLimits {
            write: Duration::from_secs(60),
            ..FrameLimits::default()
        };
        let served = Arc::clone(&daemon);
        tokio::spawn(serve_connection(
            theirs,
            served,
            limits,
            std::future::pending(),
        ));
        let patience = Duration::from_secs(20);
        let (begun, wait) = tokio::sync::oneshot::channel();
        let (go, read) = std::sync::mpsc::channel();
        let reader = tokio::task::spawn_blocking(move || {
            let mut caller = BlockingCaller::over(update_api::UpdateDaemon, ours, patience)?;
            let (mut events, mut begun) = (Vec::new(), Some(begun));
            let ended = caller.watch::<Changed>(&(), patience, |event| {
                if let Some(begun) = begun.take() {
                    let _ = begun.send(());
                    let _ = read.recv();
                    return ControlFlow::Continue(());
                }
                let last = matches!(&event, Event::State(it) if it.error.as_deref() == Some("end"));
                events.push(event);
                if last {
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            });
            assert_eq!(ended?, Ended::Stopped);
            anyhow::Ok(events)
        });
        wait.await.unwrap();
        for number in 1..=200 {
            daemon.state.publish(state(number));
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        daemon.state.publish(UpdateState {
            error: Some("end".into()),
            ..state(0)
        });
        go.send(()).unwrap();
        let events = reader.await.unwrap().unwrap();
        let missed = events.iter().position(|it| matches!(it, Event::Missed(_)));
        let missed = missed.expect("nothing was missed");
        assert!(
            matches!(events[missed], Event::Missed(16..)),
            "what waited is counted"
        );
        // What was sent before the gap is in its order, and after it comes the last one.
        let number = |event: &Event<UpdateState>| match event {
            Event::State(state) => state.error.as_ref().unwrap()[..5].parse::<usize>().unwrap(),
            Event::Missed(_) => panic!("one gap is told once"),
        };
        let before: Vec<_> = events[..missed].iter().map(number).collect();
        assert!(
            before.is_sorted() && before.last() < Some(&200),
            "{before:?}"
        );
        assert_eq!(events.len(), missed + 2);
        assert_eq!(events[missed + 1], Event::State(daemon.state.last()));
    }
}
