use anyhow::Result;
use clap::Parser;
use nm_daemon::{
    Config,
    cli::{Cli, Command},
    logging, report_error, run_command,
};

#[tokio::main]
async fn main() {
    if let Err(error) = start(Cli::parse()).await {
        report_error(&error);
        std::process::exit(1);
    }
}

async fn start(cli: Cli) -> Result<()> {
    let mut config = Config::from_environment();
    config.log_file = cli.log_file.or(config.log_file);
    if !matches!(cli.command, Command::Daemon) {
        logging::init(cli.verbose, &config, false)?;
        return run_command(cli.command, cli.direct, config).await;
    }
    // Before the log database opens, which is the first start-up work.
    let shutdown = shelllist_daemon_tokio::Shutdown::register()?;
    let log = logging::init(cli.verbose, &config, true)?;
    config.logs = log.as_ref().map(logging::LogGuard::logs);
    nm_daemon::run(config, shutdown.wait()).await
}
