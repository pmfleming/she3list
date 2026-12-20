use anyhow::{Context, Result};
use std::{path::Path, sync::atomic::AtomicBool};
use storage_daemon::{
    clean,
    model::{Trigger, now},
    scan, service, state,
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
        "daemon" => service::serve(config).await,
        "scan" => inventory(&config, false),
        "inventory" => inventory(&config, true),
        "shutdown" => {
            if let Some(run) = clean::shutdown(&config, Trigger::Shutdown.seconds(), now())? {
                println!("{}", serde_json::to_string(&run)?);
            }
            Ok(())
        }
        _ => anyhow::bail!("Usage: storage-daemon [daemon|client|scan|shutdown]"),
    }
}

// `scan` prints a fresh inventory. The scheduled `inventory` saves it for the
// panel and shutdown, and yields to an operation already running.
fn inventory(config: &storage_daemon::model::Config, scheduled: bool) -> Result<()> {
    let guard = state::try_lock(config)?;
    if scheduled && guard.is_none() {
        return Ok(());
    }
    let _guard = guard.context("Another storage inventory or cleanup is running")?;
    let policy = state::policy(config, state::Access::Locked);
    let snapshot = scan::scan(config, &policy, &AtomicBool::new(false))?;
    if scheduled {
        return state::save(&state::file(config, state::SNAPSHOT), &snapshot);
    }
    println!("{}", serde_json::to_string(&snapshot)?);
    Ok(())
}
