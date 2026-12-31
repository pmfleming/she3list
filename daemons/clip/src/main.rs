use std::io::IsTerminal;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tokio::io::AsyncReadExt;
use tracing_subscriber::EnvFilter;

use clip_daemon::{
    Config,
    backend::{ClipboardBackend, MAX_WAYLAND_SELECTION_BYTES},
    client,
    history::HistoryBackend,
    history_store::HistoryStore,
};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run clipboard capture and D-Bus with embedded Turso history storage.
    Daemon,
    /// Bridge JSON Lines on stdin/stdout to the session service.
    Client,
    /// Publish stdin to the clipboard through the running daemon.
    Publish {
        /// MIME type of the stdin content.
        #[arg(long)]
        mime: String,
    },
    /// Start a daemon-owned screenshot (region selection by default).
    Screenshot {
        #[arg(long)]
        screen: bool,
        #[arg(long)]
        annotate: bool,
    },
    /// Open and verify the history store without enabling clipboard capture.
    StoreStatus,
    /// Write all history to a new private JSON Lines archive. Stop the daemon first.
    ExportHistory {
        /// Archive to create; an existing file is never overwritten.
        output: std::path::PathBuf,
    },
    /// Add the entries of an archive to history under its retention policy.
    /// Stop the daemon first.
    ImportHistory { archive: std::path::PathBuf },
    /// Move the history store aside (kept, not deleted) so the next start is
    /// fresh. Use after exporting when a store can no longer be opened.
    ResetStore,
    /// Print stable protocol metadata and fixtures.
    Debug {
        #[command(subcommand)]
        command: DebugCommand,
    },
}

#[derive(Debug, Subcommand)]
enum DebugCommand {
    ProtocolRegistry,
    ContractFixture,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("clip_daemon=debug")),
        )
        .init();
    run(Cli::parse().command).await
}

async fn run(command: Command) -> Result<()> {
    match command {
        Command::Daemon => clip_daemon::run(Config::from_environment(), stop_signal()?).await,
        Command::Client => client::run().await,
        Command::Publish { mime } => publish_stdin(&mime).await,
        Command::Screenshot { screen, annotate } => client::screenshot(screen, annotate).await,
        Command::StoreStatus => store_status().await,
        Command::ExportHistory { output } => {
            offline_store(move |store| {
                let count = store.export(&output)?;
                eprintln!("Exported {count} entries to {}", output.display());
                Ok(())
            })
            .await
        }
        Command::ImportHistory { archive } => {
            offline_store(move |store| {
                let report = store.import(&archive)?;
                eprintln!(
                    "Imported {} entries; {} refused by the retention policy",
                    report.imported, report.skipped
                );
                Ok(())
            })
            .await
        }
        Command::ResetStore => tokio::task::spawn_blocking(reset_store).await?,
        Command::Debug { command } => print_debug(command),
    }
}

/// SIGTERM or SIGINT. Both are listened for from this call on, before the history opens.
/// That may take a while after a crash; the signal is kept for a clean shutdown, where the
/// default would kill the process.
fn stop_signal() -> Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).context("listen for SIGTERM")?;
    let mut interrupt = signal(SignalKind::interrupt()).context("listen for SIGINT")?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

async fn open_backend() -> Result<HistoryBackend> {
    let open = || HistoryBackend::open(&Config::from_environment());
    Ok(tokio::task::spawn_blocking(open).await??)
}

fn reset_store() -> Result<()> {
    match HistoryStore::reset(HistoryStore::configured_path(&Config::from_environment())?)? {
        Some(backup) => eprintln!("History store moved to {}", backup.display()),
        None => eprintln!("No history store to reset"),
    }
    Ok(())
}

fn print_debug(command: DebugCommand) -> Result<()> {
    let value = match command {
        DebugCommand::ProtocolRegistry => clip_api::registry(),
        DebugCommand::ContractFixture => clip_api::fixtures::contract_fixture()?,
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

async fn publish_stdin(mime: &str) -> Result<()> {
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take(MAX_WAYLAND_SELECTION_BYTES + 1)
        .read_to_end(&mut bytes)
        .await?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_WAYLAND_SELECTION_BYTES,
        "stdin exceeds the hard clipboard limit of {MAX_WAYLAND_SELECTION_BYTES} bytes"
    );
    client::publish(mime, bytes).await
}

/// Run `work` on the history store without a daemon. The store's owner lock
/// makes this fail cleanly while the daemon is running.
async fn offline_store(
    work: impl FnOnce(&HistoryStore) -> Result<()> + Send + 'static,
) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let store = HistoryStore::open_configured(&Config::from_environment())?;
        let result = work(&store);
        result.and(store.shutdown().map_err(Into::into))
    })
    .await?
}

async fn store_status() -> Result<()> {
    let backend = open_backend().await?;
    let status = backend.status().await;
    // Never print clipboard IDs, previews, MIME values, or content.
    let report = serde_json::to_string_pretty(&status);
    let shutdown = backend.shutdown().await;
    println!("{}", report?);
    shutdown?;
    anyhow::ensure!(status.available, "History store is unavailable");
    Ok(())
}
