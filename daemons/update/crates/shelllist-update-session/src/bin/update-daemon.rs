use std::io::IsTerminal;

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use shelllist_daemon_tokio::Shutdown;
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

fn main() -> Result<()> {
    shelllist_daemon_tokio::take_notify_socket();
    start()
}

#[tokio::main]
async fn start() -> Result<()> {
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
            // Before the daemon answers on its socket: a stop during the start is kept.
            let shutdown = Shutdown::register()?;
            let notifications = NotificationService::desktop();
            run(Config::from_environment(), notifications, shutdown.wait()).await
        }
    }
}
