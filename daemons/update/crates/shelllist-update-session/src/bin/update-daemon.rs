use std::io::IsTerminal;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use shelllist_update_session::{Config, NotificationService, run};
use tracing_subscriber::EnvFilter;

/// The updates of this computer, for the person who uses it.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon of this session.
    Daemon,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .without_time() // journald timestamps each line
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,turso_core=warn")),
        )
        .init();
    match Cli::parse().command {
        Command::Daemon => {
            ensure!(
                !rustix::process::geteuid().is_root(),
                "The update daemon must run as a user"
            );
            let notifications = NotificationService::desktop();
            run(Config::from_environment(), notifications, stop_signal()?).await
        }
    }
}

/// SIGTERM or SIGINT. Both are listened for from this call on, before the daemon answers on
/// its socket.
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
