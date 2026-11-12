use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub async fn get(params: Value) -> Result<Value> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Query {
        package: String,
        store_path: Option<String>,
    }
    let query: Query = serde_json::from_value(params.clone())?;
    ensure!(
        query.package.len() <= 256 && query.store_path.as_ref().is_none_or(|s| s.len() <= 512),
        "policy query too large"
    );
    let worker = std::env::var_os("BAR_DAEMON_UPDATE_WORKER")
        .unwrap_or_else(|| "/run/current-system/sw/bin/update-worker".into());
    let mut child = tokio::process::Command::new(worker)
        .args(["package-policy", &params.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("missing policy reply")?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(
        bytes.len() <= 256 * 1024 && child.wait().await?.success(),
        "package policy unavailable"
    );
    Ok(json!({"package_policy":serde_json::from_slice::<Value>(&bytes)?}))
}

pub async fn set(params: Value) -> Result<Value> {
    let data = params.to_string();
    ensure!(data.len() <= 16384, "policy request too large");
    let mut stream = tokio::net::UnixStream::connect("/run/nixos-package-policy.sock")
        .await
        .context("package policy service unavailable")?;
    stream.write_all(format!("{data}\n").as_bytes()).await?;
    stream.shutdown().await?;
    let mut bytes = Vec::new();
    stream.take(256 * 1024 + 1).read_to_end(&mut bytes).await?;
    ensure!(bytes.len() <= 256 * 1024, "policy response too large");
    let reply: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        reply["ok"] == true,
        "{}",
        reply["error"].as_str().unwrap_or("policy save failed")
    );
    Ok(json!({"package_policy":reply["policy"]}))
}
