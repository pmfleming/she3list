use crate::{config::Config, process::Runner};
use anyhow::{Context, Result, ensure};
use shelllist_update_status::actions::{REQUEST_LIMIT, Reply, unit};
use std::io::{Read, Write};

// Systemd admits one connection on the root:wheel socket and supplies its
// connected descriptor on stdin/stdout. No unit properties or job modes travel
// over this socket.
pub async fn serve(config: &Config, runner: &Runner) -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(REQUEST_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    let result = request(config, runner, &bytes).await;
    let reply = Reply {
        error: result
            .err()
            .map(|error| format!("{error:#}").chars().take(1000).collect()),
    };
    std::io::stdout()
        .lock()
        .write_all(&serde_json::to_vec(&reply)?)?;
    Ok(())
}

async fn request(config: &Config, runner: &Runner, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 <= REQUEST_LIMIT,
        "Update action is too large"
    );
    let (_, unit) = unit(serde_json::from_slice(bytes).context("Invalid update action")?)
        .map_err(anyhow::Error::msg)?;
    let Some(unit) = unit else {
        return crate::update::reboot(config, runner).await;
    };
    runner
        .run(
            "systemctl",
            &["--no-block", "--job-mode=fail", "start", &unit],
        )
        .await
        .with_context(|| format!("Start {unit}"))?;
    Ok(())
}
