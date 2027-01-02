use anyhow::{Context as _, Result, bail};
use shelllist_daemon_tokio::Shutdown;
use std::{
    io::{IsTerminal as _, Write as _},
    path::{Path, PathBuf},
};
use storage_daemon::{load_config, report};
use tracing_subscriber::EnvFilter;

const USAGE: &str = "Usage: storage-daemon [daemon|scan]

  daemon  keeps the storage of this session (what it does without a word)
  scan    has the running daemon measure, and prints what it found";

fn main() -> Result<()> {
    shelllist_daemon_tokio::take_notify_socket();
    let mut words = std::env::args().skip(1);
    let command = words.next();
    if words.next().is_some() {
        bail!("{USAGE}");
    }
    match command.as_deref() {
        None | Some("daemon") => {
            let runtime = tokio::runtime::Runtime::new()?;
            let ended = runtime.block_on(daemon());
            // Without a word more to a thread whose step does not end.
            runtime.shutdown_background();
            ended
        }
        Some("scan") => {
            let report = report::scan(&runtime_dir()?)?;
            // Whoever reads only the beginning has closed it, and that is no fault.
            let _ = std::io::stdout().write_all(report.as_bytes());
            Ok(())
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(_) => bail!("{USAGE}"),
    }
}

fn runtime_dir() -> Result<PathBuf> {
    let directory = std::env::var_os("XDG_RUNTIME_DIR");
    let directory = directory.context("XDG_RUNTIME_DIR is required for the socket")?;
    Ok(directory.into())
}

async fn daemon() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,storage_daemon=debug")),
        )
        .init();
    // Before anything else: a stop during the start is kept until the daemon listens.
    let shutdown = Shutdown::register()?;
    let path = std::env::var_os("STORAGE_DAEMON_CONFIG");
    let path = path.map_or_else(|| "/etc/storage-daemon.json".into(), PathBuf::from);
    let config = load_config(Path::new(&path))?;
    storage_daemon::run(config, &runtime_dir()?, shutdown.wait()).await
}
