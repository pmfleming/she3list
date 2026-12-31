//! The whole daemon, on threads of its own.
use std::{future::pending, time::Duration};

use anyhow::{Context, Result};
use tokio::{
    runtime::{Builder, Runtime},
    sync::oneshot,
    time::Instant,
};

use super::serve;
use crate::{Config, bluez::RecoveringBackend, pairing::PairingBroker};

/// How long what was told to end may take before it is broken off.
const STOP_LIMIT: Duration = Duration::from_secs(1);
/// The same for work that nobody can break off: files, and what PipeWire was asked. The
/// longest wait for an answer of PipeWire is of eight seconds.
const BLOCKING_LIMIT: Duration = Duration::from_secs(15);
/// `bluer` never ends two idle tasks of a session with BlueZ, nor closes its connection. If
/// the session was given up while it began, there may be fewer.
const LEFT_BY_BLUER: usize = 2;

/// The whole daemon, from its files to its socket, until `stop` ends.
///
/// `stop` is first looked at when the daemon has started. The daemon runs on threads of its
/// own, and they end with it: when this returns, no task, thread, socket or bus connection
/// of the daemon is left. What BlueZ or obexd has not answered a few seconds after the stop
/// is broken off then, as when a process ends; a question to PipeWire is waited for. Whoever
/// drops this instead of waiting for it ends the daemon as well, but without the usual
/// clean-up.
pub async fn run(config: Config, stop: impl Future<Output = ()>) -> Result<()> {
    let threads = Threads::start()?;
    let (started, has_started) = oneshot::channel();
    let (ask, asked) = oneshot::channel::<()>();
    let mut daemon = threads.runtime().spawn(whole(config, async move {
        let _ = started.send(());
        let _ = asked.await;
    }));
    let stop = async move {
        if has_started.await.is_err() {
            // It ends by itself.
            pending::<()>().await;
        }
        stop.await;
    };
    let ended = tokio::select! {
        ended = &mut daemon => ended,
        () = stop => {
            drop(ask);
            daemon.await
        }
    };
    let sessions = ended.as_ref().map_or(0, |(_, sessions)| *sessions);
    threads.end(sessions * LEFT_BY_BLUER).await;
    ended.context("bt-daemon broke down")?.0
}

/// Returns, with the result, how many sessions with BlueZ were begun.
async fn whole(config: Config, stop: impl Future<Output = ()>) -> (Result<()>, usize) {
    let backend = match RecoveringBackend::load(&config) {
        Ok(backend) => backend,
        Err(error) => return (Err(error), 0),
    };
    let pairing = PairingBroker::new(backend.identity_registry());
    backend.start_recovery(pairing.clone());
    let result = serve(backend.clone(), pairing.clone(), &config, stop).await;
    let saved = backend.shutdown(&pairing).await;
    (result.and(saved), backend.sessions())
}

struct Threads(Option<Runtime>);

impl Threads {
    fn start() -> Result<Self> {
        let runtime = Builder::new_multi_thread()
            .thread_name("bt-daemon")
            .enable_all()
            .build()
            .context("start the threads of bt-daemon")?;
        Ok(Self(Some(runtime)))
    }

    fn runtime(&self) -> &Runtime {
        self.0
            .as_ref()
            .expect("the threads run until they are ended")
    }

    /// Waits until no more than `expected` tasks are left, and then ends every thread.
    async fn end(mut self, expected: usize) {
        let metrics = self.runtime().metrics();
        let limit = Instant::now() + STOP_LIMIT;
        while metrics.num_alive_tasks() > expected && Instant::now() < limit {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let left = metrics.num_alive_tasks();
        if left > expected {
            tracing::warn!(left, expected, "tasks have outlived the stop of bt-daemon");
        }
        let Some(runtime) = self.0.take() else { return };
        let ended = tokio::task::spawn_blocking(move || {
            let since = std::time::Instant::now();
            runtime.shutdown_timeout(BLOCKING_LIMIT);
            since.elapsed() < BLOCKING_LIMIT
        });
        if !ended.await.unwrap_or(false) {
            tracing::warn!("blocking work has outlived the stop of bt-daemon");
        }
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        // Here nobody can wait.
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}
