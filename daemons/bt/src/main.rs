use std::{
    io::{IsTerminal, Write},
    process::ExitCode,
};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use bt_daemon::{Config, log::WithoutAddresses, probe};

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
    /// Ask BlueZ, and print the adapters and the devices.
    ProbeBluez,
    /// Ask PipeWire, and print the devices that have sound.
    ProbeAudio,
}

// The daemon has threads of its own.
#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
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
        Command::ProbeBluez => print(&probe::bluez(&Config::from_environment()).await?),
        Command::ProbeAudio => print(&probe::sound()?),
    }
}

fn print(text: &str) -> Result<()> {
    Ok(std::io::stdout().write_all(text.as_bytes())?)
}
