use std::io::IsTerminal;

use anyhow::{Context, Result};
use app_api::fixtures;
use app_daemon::{Config, client};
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
    /// Run the session D-Bus service.
    Daemon,
    /// Bridge JSON Lines on stdin/stdout to the session service.
    Client,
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
    ResourceContractFixture,
    EventContractFixture,
    ReplyContractFixture,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("app_daemon=debug")),
        )
        .init();
    match Cli::parse().command {
        Command::Daemon => app_daemon::run(Config::from_environment(), stop_signal()?).await,
        Command::Client => client::run().await,
        Command::Debug { command } => {
            let value = match command {
                DebugCommand::ProtocolRegistry => app_api::registry(),
                DebugCommand::ContractFixture => fixtures::contract_fixture()?,
                DebugCommand::ResourceContractFixture => fixtures::resource_contract_fixture()?,
                DebugCommand::EventContractFixture => fixtures::event_contract_fixture(),
                DebugCommand::ReplyContractFixture => fixtures::reply_contract_fixture(),
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(())
        }
    }
}

/// SIGTERM or SIGINT. Both are listened for from this call on, before the daemon answers
/// on the bus. A client may ask for the end while old launches are still being recovered;
/// the signal is kept for a clean shutdown, where the default would kill the process.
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
