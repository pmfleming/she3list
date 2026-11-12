use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

pub async fn get(params: Value, detail: bool) -> Result<Value> {
    let query: shelllist_update_status::generations::Query = serde_json::from_value(params)?;
    ensure!(
        query.generation.is_some() == detail && query.offset <= 10000 && query.query.len() <= 200,
        "invalid generation request"
    );
    let worker = std::env::var_os("BAR_DAEMON_UPDATE_WORKER")
        .unwrap_or_else(|| "/run/current-system/sw/bin/update-worker".into());
    let mut child = tokio::process::Command::new(worker)
        .args(["generation-read", &serde_json::to_string(&query)?])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let read = async {
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .context("missing generation response")?
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(
            bytes.len() <= 2 * 1024 * 1024,
            "generation response too large"
        );
        ensure!(
            child.wait().await?.success(),
            "generation metadata unavailable"
        );
        let value: Value = serde_json::from_slice(&bytes)?;
        Ok(if detail {
            json!({"generation":value})
        } else {
            json!({"generations":value})
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(4), read)
        .await
        .context("generation read timed out")?
}
