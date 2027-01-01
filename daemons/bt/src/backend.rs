use std::{error::Error, fmt, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::broadcast;

use bt_api::{
    model::Snapshot,
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange, Param},
    replies::ErrorCode,
};

/// Thread-safe callback for non-sensitive operation stage names.
pub type OperationProgress = Arc<dyn Fn(&'static str) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Stable failure categories used to derive bt-api codes and retryability.
pub enum BackendErrorKind {
    Timeout,
    DeviceUnavailable,
    Rejected,
    Unavailable,
    InvalidInput,
    OperationFailed,
}

impl BackendErrorKind {
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::Timeout => ErrorCode::Timeout,
            Self::DeviceUnavailable => ErrorCode::DeviceUnavailable,
            Self::Rejected => ErrorCode::Rejected,
            Self::Unavailable => ErrorCode::BluezUnavailable,
            Self::InvalidInput => ErrorCode::ValidationError,
            Self::OperationFailed => ErrorCode::OperationFailed,
        }
    }

    pub const fn retryable(self) -> bool {
        matches!(self.code().retryable(), Some(true))
    }

    /// Wraps `message` as a classified failure of this kind.
    pub fn error(self, message: impl Into<String>) -> anyhow::Error {
        BackendError::new(self, message).into()
    }
}

#[derive(Debug)]
/// A classified backend failure whose kind survives additional anyhow context.
pub struct BackendError {
    pub kind: BackendErrorKind,
    message: String,
}

impl BackendError {
    pub fn new(kind: BackendErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for BackendError {}

/// A parameter that the backend has come to. A wrong one is refused as wrong input.
pub(crate) fn needed<T>(param: &Param<T>) -> Result<&T> {
    param
        .get()
        .map_err(|refused| BackendErrorKind::InvalidInput.error(refused))
}

#[derive(Debug, Clone)]
/// Local and remote transport addresses resolved from an opaque device key.
pub struct ObexTarget {
    pub source: String,
    pub destination: String,
}

#[derive(Debug, Clone)]
/// Client-facing identity resolved for an incoming OBEX peer.
pub struct ObexRemote {
    pub device_key: String,
    pub name: String,
}

#[async_trait]
/// Injectable Bluetooth backend used by request coordinators and hardware-free tests.
/// Implementations must validate current hardware state, even when a prior snapshot
/// advertised an operation as available. Adapter setters return the write acknowledgement
/// separately from snapshot reads, so a failed read cannot erase a known applied write.
pub trait BluetoothBackend: Send + Sync {
    fn subscribe_changes(&self) -> broadcast::Receiver<()>;
    async fn snapshot(&self) -> Result<Snapshot>;
    async fn set_powered(&self, adapter_key: Option<&str>, powered: bool) -> Result<Snapshot>;
    async fn set_scanning(&self, adapter_key: Option<&str>, enabled: bool) -> Result<Snapshot>;
    async fn adapter_operation(
        &self,
        adapter_key: &str,
        operation: &AdapterOperation,
    ) -> Result<()>;
    async fn update_management(&self, change: &Param<ManagementChange>) -> Result<Snapshot>;
    async fn update_device_policy(
        &self,
        device_key: &str,
        change: &Param<DevicePolicyChange>,
    ) -> Result<Snapshot>;
    /// Persist only, without reacquiring the caller-held device gate.
    fn remember_audio_profile(&self, _device_key: &str, _profile_key: &str) -> Result<()> {
        anyhow::bail!("audio profile persistence is unavailable")
    }
    async fn obex_target(&self, device_key: &str) -> Result<ObexTarget>;
    async fn obex_remote(&self, source: &str, destination: &str) -> Result<ObexRemote>;
    async fn device_operation(
        &self,
        device_key: &str,
        operation: &DeviceOperation,
        progress: OperationProgress,
    ) -> Result<Snapshot>;
}
