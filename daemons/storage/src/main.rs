use anyhow::{Context, Result};
use shelllist_daemon_tokio::Shutdown;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use storage_daemon::{
    clean,
    model::{Trigger, now},
    scan, service, state, tend,
};

#[tokio::main]
async fn main() -> Result<()> {
    let command = std::env::args().nth(1).unwrap_or_else(|| "daemon".into());
    if command == "client" {
        return shelllist_daemon_tokio::run_jsonl_client(
            shelllist_daemon_tokio::JsonlClientConfig {
                endpoint: service::ENDPOINT,
                correlation: shelllist_daemon_tokio::BasicCorrelation,
                pending_event_limit: 16,
                max_in_flight_requests: 16,
                shutdown_timeout: Some(std::time::Duration::from_secs(5)),
            },
        )
        .await;
    }
    let path = std::env::var("STORAGE_DAEMON_CONFIG")
        .unwrap_or_else(|_| "/etc/storage-daemon.json".into());
    let config = state::load_config(Path::new(&path))?;
    match command.as_str() {
        "daemon" => service::serve(config, Shutdown::register()?).await,
        "scan" => inventory(&config, false),
        "inventory" => inventory(&config, true),
        "shutdown" => {
            if let Some(run) = clean::shutdown(&config, Trigger::Shutdown.seconds(), now())? {
                println!("{}", serde_json::to_string(&run)?);
            }
            Ok(())
        }
        "tend" => tending(config).await,
        _ => anyhow::bail!("Usage: storage-daemon [daemon|client|scan|shutdown|tend]"),
    }
}

// The timer's cleanup while running. systemd stops it before shutdown cleanup:
// SIGTERM stops it at the next file, recording what it left half-removed so
// that the next cleanup finishes it.
async fn tending(config: storage_daemon::model::Config) -> Result<()> {
    let shutdown = Shutdown::register()?;
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let mut work = tokio::task::spawn_blocking(move || tend::tend(&config, now(), &stop));
    let finished = tokio::select! {
        finished = &mut work => finished,
        () = shutdown.wait() => {
            cancel.store(true, Ordering::Relaxed);
            work.await
        }
    };
    if let Some(run) = finished?? {
        println!("{}", serde_json::to_string(&run)?);
    }
    Ok(())
}

// `scan` prints a fresh inventory, measured as a manual scan is. The scheduled
// `inventory` measures observation roots thoroughly, saves it for the panel
// and shutdown, and yields to an operation already running.
fn inventory(config: &storage_daemon::model::Config, scheduled: bool) -> Result<()> {
    let guard = state::try_lock(config)?;
    if scheduled && guard.is_none() {
        return Ok(());
    }
    let _guard = guard.context("Another storage inventory or cleanup is running")?;
    let _announced = state::announce(config, state::Activity::Inventory);
    let policy = state::policy(config, state::Access::Locked);
    let cancel = AtomicBool::new(false);
    if scheduled {
        let snapshot = scan::inventory(config, &policy, &cancel)?;
        return state::save_snapshot(config, &snapshot);
    }
    let previous = state::snapshot(config, state::Access::Locked);
    let snapshot = scan::rescan(config, &policy, &cancel, previous.as_ref())?;
    println!("{}", serde_json::to_string(&snapshot)?);
    Ok(())
}
