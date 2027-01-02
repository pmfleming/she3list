//! User-owned reporting bridge. No privileged operations or approval writes.
use anyhow::{Result, ensure};
fn main() -> Result<()> {
    ensure!(
        !rustix::process::geteuid().is_root(),
        "Manual update reports require a user session"
    );
    // For whoever runs the rebuild, and that is where its other words go.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .init();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 2 && args[0] == "import-manual",
        "Usage: update-ledger import-manual DIRECTORY"
    );
    shelllist_update_session::updates::manual::import_history(std::path::Path::new(&args[1]))
}
