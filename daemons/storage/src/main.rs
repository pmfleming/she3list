use anyhow::{Context, Result};
use std::{path::Path, sync::atomic::AtomicBool};
use storage_daemon::{clean, model::*, scan, service, state};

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
    let config: Config = state::load(Path::new(&path))?.context("Storage configuration missing")?;
    config.validate()?;
    match command.as_str() {
        "daemon" => service::serve(config).await,
        "scan" | "inventory" => {
            let guard = state::try_lock(&config)?;
            if command == "inventory" && guard.is_none() {
                return Ok(());
            }
            let _guard = guard.context("Another storage inventory or cleanup is running")?;
            let policy = state::policy(&config)?;
            let snapshot = scan::scan(&config, &policy, &AtomicBool::new(false))?;
            if command == "inventory" {
                state::save(&state::directory(&config).join("snapshot.json"), &snapshot)?;
                return Ok(());
            }
            println!("{}", serde_json::to_string(&snapshot)?);
            Ok(())
        }
        "shutdown" => {
            let policy = state::policy(&config)?;
            if !policy.shutdown_enabled {
                return Ok(());
            }
            // Use the last measured plan. Revalidation is mandatory; shutdown
            // never walks the whole disk, waits on a scan, or widens this preview.
            if let Some(snapshot) =
                state::load::<Snapshot>(&state::directory(&config).join("snapshot.json"))?
            {
                let run = clean::clean(
                    &config,
                    &policy,
                    &snapshot,
                    "shutdown",
                    &AtomicBool::new(false),
                    45,
                    now(),
                )?;
                println!("{}", serde_json::to_string(&run)?);
            }
            Ok(())
        }
        _ => anyhow::bail!("Usage: storage-daemon [daemon|client|scan|shutdown]"),
    }
}
