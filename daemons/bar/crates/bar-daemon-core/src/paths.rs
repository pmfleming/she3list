use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{AtomicFilePolicy, XdgRoot, api::Daemon, resolve_xdg_path};

pub(crate) fn data_file(root: XdgRoot, name: &str) -> PathBuf {
    resolve_xdg_path(root, "bar-daemon", Path::new(name))
        .unwrap_or_else(|| PathBuf::from("bar-daemon").join(name))
}

pub(crate) fn runtime_dir() -> Result<PathBuf> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR");
    let folder = folder.context("XDG_RUNTIME_DIR is required for the sockets")?;
    Ok(folder.into())
}

/// Where the daemon `D` answers.
pub(crate) fn socket<D: Daemon>() -> Result<PathBuf> {
    Ok(runtime_dir()?.join(format!("{}.sock", D::SOCKET)))
}

pub(crate) async fn load_json_or_default<T>(path: &Path, subject: &str) -> Result<T>
where
    T: DeserializeOwned + Default,
{
    match tokio::fs::read(path).await {
        Ok(contents) => serde_json::from_slice(&contents)
            .with_context(|| format!("parse {subject} {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

pub(crate) async fn save_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    shelllist_daemon_tokio::write_bytes_atomic_async(
        path.to_owned(),
        serde_json::to_vec_pretty(value)?,
        AtomicFilePolicy::DURABLE,
    )
    .await
}

/// This successful return remains the durability barrier before hardware changes.
pub(crate) fn save_bytes_durable(path: &Path, contents: &[u8]) -> Result<()> {
    shelllist_daemon_core::write_bytes_atomic(path, contents, AtomicFilePolicy::DURABLE)
        .with_context(|| format!("persist {}", path.display()))
}
