use std::io::IsTerminal;

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use clip_api::params::FileSelectionOperation;
use clip_daemon::{
    Config,
    backend::ClipboardBackend,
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
    /// Run clipboard capture and the socket with embedded Turso history storage.
    Daemon,
    /// Publish stdin to the clipboard through the running daemon.
    Publish {
        /// MIME type of the stdin content.
        #[arg(long)]
        mime: String,
    },
    /// Put files on the clipboard through the running daemon, as a file manager does.
    PublishFiles {
        /// Whoever pastes them moves them.
        #[arg(long)]
        cut: bool,
        /// Absolute paths, at most 100.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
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
    /// Move the history store aside so the next start is fresh. It is kept until the
    /// history is wiped the next time. Use after exporting when a store can no longer be
    /// opened.
    ResetStore,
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
        Command::Daemon => {
            // Before the history store opens, which can take a while to recover.
            let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
            clip_daemon::run(Config::from_environment(), shutdown.wait()).await
        }
        Command::Publish { mime } => {
            asked(move |runtime_dir| client::publish(runtime_dir, mime, std::io::stdin())).await
        }
        Command::PublishFiles { cut, paths } => {
            let operation = if cut {
                FileSelectionOperation::Cut
            } else {
                FileSelectionOperation::Copy
            };
            asked(move |runtime_dir| client::publish_files(runtime_dir, operation, paths)).await
        }
        Command::Screenshot { screen, annotate } => {
            asked(move |runtime_dir| client::screenshot(runtime_dir, screen, annotate)).await
        }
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
    }
}

async fn open_backend() -> Result<HistoryBackend> {
    let open = || HistoryBackend::open(&Config::from_environment());
    Ok(tokio::task::spawn_blocking(open).await??)
}

fn reset_store() -> Result<()> {
    match HistoryStore::reset(HistoryStore::configured_path(&Config::from_environment())?)? {
        Some(backup) => eprintln!(
            "History store moved to {}; the next wipe deletes it",
            backup.display()
        ),
        None => eprintln!("No history store to reset"),
    }
    Ok(())
}

/// Ask the running daemon, away from the runtime.
async fn asked(
    question: impl FnOnce(Option<&std::path::Path>) -> Result<()> + Send + 'static,
) -> Result<()> {
    let runtime_dir = Config::from_environment().runtime_dir;
    tokio::task::spawn_blocking(move || question(runtime_dir.as_deref())).await?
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
    let shutdown = backend.shutdown().await;
    println!("engine: {}\nstate: {}", status.engine, status.detail);
    shutdown?;
    anyhow::ensure!(status.available, "History store is unavailable");
    Ok(())
}
