//! What the five session daemons have in common when they start.

/// Default diagnostics for owned implementation/provider crates only.
pub fn default_log_filter() -> &'static str {
    "bar_daemon=info,bar_daemon_core=info,bar_audio_native=info,bar_power_events=info,bar_sharing_native=info,shelllist_daemon_tokio=info,shelllist_hyprland=info"
}

/// The command line of a daemon that only runs. `name` is that of its program.
pub async fn serve<F>(name: &'static str, run: fn() -> F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = anyhow::Result<()>>,
{
    use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
    use std::io::IsTerminal;
    #[derive(Parser)]
    #[command(version)]
    struct Args {
        #[command(subcommand)]
        command: Command,
    }
    #[derive(Subcommand)]
    enum Command {
        /// Run the daemon of this session.
        Daemon,
    }
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| default_log_filter().into()),
        )
        .init();
    let args = Args::from_arg_matches(&Args::command().name(name).get_matches())?;
    match args.command {
        Command::Daemon => run().await,
    }
}
