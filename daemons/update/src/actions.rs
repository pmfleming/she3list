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
    let mut output = std::io::stdout().lock();
    output.write_all(&serde_json::to_vec(&reply)?)?;
    output.flush()?;
    Ok(())
}

/// Validate and admit one request; `serve` frames it. Public for fixtures.
pub async fn request(config: &Config, runner: &Runner, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 <= REQUEST_LIMIT,
        "Update action is too large"
    );
    let params: serde_json::Value =
        serde_json::from_slice(bytes).context("Invalid update action")?;
    let (action, unit) = unit(params.clone()).map_err(anyhow::Error::msg)?;
    let Some(unit) = unit else {
        return crate::update::reboot(config, runner).await;
    };
    let admission = (action == "update" || action == "recover")
        .then(|| crate::fs::lock(&config.deployment_lock, false))
        .transpose()?;
    if admission.as_ref().is_some_and(Option::is_none) {
        anyhow::bail!("A rebuild or update is already running");
    }
    if action == "recover" {
        // The unit re-takes both locks; this only answers the panel promptly.
        ensure!(
            crate::update::recovery_pending(config),
            "No interrupted deployment needs recovery"
        );
    }
    if action == "update" {
        crate::update::refusal(config).map_err(anyhow::Error::msg)?;
        let previous = crate::pending::load(config).ok().flatten();
        let set = crate::pending::compute(config, crate::job::now(), previous.as_ref());
        let attempt = crate::update::last_attempt(config);
        ensure!(
            crate::update::plans(&set, attempt.as_ref())
                .iter()
                .any(|plan| params["plan"] == plan.id),
            "The pending updates changed since they were shown; refresh and try again"
        );
    }
    drop(admission);
    runner
        .run(
            "systemctl",
            &["--no-block", "--job-mode=fail", "start", &unit],
        )
        .await
        .with_context(|| format!("Start {unit}"))?;
    Ok(())
}
