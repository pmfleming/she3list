use std::io::IsTerminal;

use anyhow::Result;
use app_daemon::Config;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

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
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("app_daemon=debug")),
        )
        .init();
    match Cli::parse().command {
        Command::Daemon => {
            // Before the daemon answers on its socket. A client may ask for the end while old
            // launches are still being recovered, and that is kept for a clean end.
            let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
            app_daemon::run(Config::from_environment(), shutdown.wait()).await
        }
    }
}
