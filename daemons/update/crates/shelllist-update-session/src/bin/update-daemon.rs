fn main() -> anyhow::Result<()> {
    shelllist_daemon_tokio::take_notify_socket();
    start()
}

#[tokio::main]
async fn start() -> anyhow::Result<()> {
    // systemd captures stderr into the user journal. Without a subscriber every
    // watcher, history and tray warning was silently discarded.
    use std::io::IsTerminal;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .without_time() // journald timestamps each line
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,turso_core=warn")),
        )
        .init();
    let result = shelllist_update_session::service::serve().await;
    if let Err(error) = &result {
        tracing::error!(error = %format_args!("{error:#}"), "Update session service stopped");
    }
    result
}
