//! Bounded reads from the installed update worker, plus the policy socket.
//! No shell, sudo, caller-supplied program or deployment effect.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const POLICY_SOCKET: &str = "/run/nixos-package-policy.sock";
const MAX_POLICY_BYTES: u64 = 256 * 1024;
const MAX_GENERATION_BYTES: usize = 2 * 1024 * 1024;
/// Inside the desktop's five-second request deadline.
const DEADLINE: Duration = Duration::from_secs(4);

/// Send one request, close the write side, and read a bounded reply.
pub(crate) async fn exchange(
    stream: &mut tokio::net::UnixStream,
    request: &[u8],
    limit: u64,
    too_large: &str,
) -> Result<Vec<u8>> {
    stream.write_all(request).await?;
    stream.shutdown().await?;
    let mut bytes = Vec::new();
    stream.take(limit + 1).read_to_end(&mut bytes).await?;
    ensure!(
        u64::try_from(bytes.len()).is_ok_and(|len| len <= limit),
        "{too_large}"
    );
    Ok(bytes)
}

pub(crate) fn executable() -> PathBuf {
    std::env::var_os("BAR_DAEMON_UPDATE_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/run/current-system/sw/bin/update-worker".into())
}

struct ProcessGroup(Option<rustix::process::Pid>);
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // Retire descendants in the reader's group on cancellation. The
            // worker has a shorter internal deadline to drain its own groups.
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

/// Successful stdout of `worker args`, at most `limit` bytes within `deadline`.
pub(crate) async fn read(
    worker: &Path,
    args: &[&str],
    limit: usize,
    deadline: Duration,
    label: &str,
) -> Result<Vec<u8>> {
    ensure!(
        worker.is_absolute(),
        "Update worker executable must be an absolute path"
    );
    let read = async {
        let mut child = tokio::process::Command::new(worker)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .context("Open installed update-worker")?;
        let mut group = ProcessGroup(
            child
                .id()
                .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
        );
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .context("Worker output missing")?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(bytes.len() <= limit, "{label} exceeds {limit} bytes");
        let status = child.wait().await?;
        group.0 = None;
        ensure!(status.success(), "{label} failed: {status}");
        Ok(bytes)
    };
    tokio::time::timeout(deadline, read)
        .await
        .with_context(|| format!("{label} timed out"))?
}

pub async fn package_policy(params: Value) -> Result<Value> {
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
    let params = params.to_string();
    let bytes = read(
        &executable(),
        &["package-policy", &params],
        MAX_POLICY_BYTES as usize,
        DEADLINE,
        "Package policy",
    )
    .await?;
    Ok(json!({"package_policy":serde_json::from_slice::<Value>(&bytes)?}))
}

pub async fn set_package_policy(params: Value) -> Result<Value> {
    let data = params.to_string();
    ensure!(data.len() <= 16384, "policy request too large");
    let mut stream = tokio::net::UnixStream::connect(POLICY_SOCKET)
        .await
        .context("package policy service unavailable")?;
    let bytes = exchange(
        &mut stream,
        format!("{data}\n").as_bytes(),
        MAX_POLICY_BYTES,
        "policy response too large",
    )
    .await?;
    let reply: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        reply["ok"] == true,
        "{}",
        reply["error"].as_str().unwrap_or("policy save failed")
    );
    Ok(json!({"package_policy":reply["policy"]}))
}

pub async fn generations(params: Value, detail: bool) -> Result<Value> {
    let query: shelllist_update_status::generations::Query = serde_json::from_value(params)?;
    ensure!(
        query.generation.is_some() == detail && query.offset <= 10000 && query.query.len() <= 200,
        "invalid generation request"
    );
    let query = serde_json::to_string(&query)?;
    let bytes = read(
        &executable(),
        &["generation-read", &query],
        MAX_GENERATION_BYTES,
        DEADLINE,
        "Generation metadata",
    )
    .await?;
    let value: Value = serde_json::from_slice(&bytes)?;
    Ok(if detail {
        json!({"generation":value})
    } else {
        json!({"generations":value})
    })
}
