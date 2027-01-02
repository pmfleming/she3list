use std::{
    io::{IsTerminal, Write},
    process::ExitCode,
    sync::Arc,
};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use bt_daemon::{
    Config, api, audio, backend::BluetoothBackend, bluez::BluezBackend, client, daemon,
    log::WithoutAddresses,
};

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
    /// Bridge a frontend-owned JSON Lines session through the D-Bus daemon.
    Client,
    /// Verify BlueZ access and print the current bt-api snapshot.
    ProbeBluez,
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
    AudioProbe,
}

fn main() -> ExitCode {
    shelllist_daemon_tokio::take_notify_socket();
    start()
}

// The daemon has threads of its own.
#[tokio::main(flavor = "current_thread")]
async fn start() -> ExitCode {
    tracing_subscriber::fmt()
        .with_writer(|| WithoutAddresses(std::io::stderr()))
        .with_target(true)
        .with_ansi(std::io::stderr().is_terminal())
        .with_thread_ids(true)
        .with_line_number(true)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("bt_daemon=debug")),
        )
        .init();
    let Err(error) = run().await else {
        return ExitCode::SUCCESS;
    };
    tracing::error!(error = %error, error_chain = %format!("{error:#}"), "bt-daemon terminated with an error");
    // Also without the log. Returned from here, it would be written with its addresses.
    let error = format!("Error: {error:?}\n");
    let _ = WithoutAddresses(std::io::stderr()).write_all(error.as_bytes());
    ExitCode::FAILURE
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    tracing::info!(command = ?cli.command, "bt-daemon command started");
    match cli.command {
        Command::Daemon => {
            let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
            bt_daemon::run(Config::from_environment(), shutdown.wait()).await
        }
        Command::Client => client::run().await,
        Command::ProbeBluez => {
            let bluez = Arc::new(BluezBackend::new(&Config::from_environment()).await?);
            bluez.start_monitoring();
            let backend: Arc<dyn BluetoothBackend> = bluez;
            println!(
                "{}",
                serde_json::to_string_pretty(&api::probe(&*backend).await)?
            );
            Ok(())
        }
        Command::Debug { command } => {
            let value = match command {
                DebugCommand::ProtocolRegistry => bt_api::registry(),
                DebugCommand::ContractFixture => daemon::contract_fixture()?,
                DebugCommand::AudioProbe => serde_json::to_value(audio::probe()?)?,
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(())
        }
    }
}
