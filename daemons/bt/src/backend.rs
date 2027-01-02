use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::broadcast;

use bt_api::{
    bluetooth::After,
    model::Snapshot,
    params::{AdapterOperation, DeviceOperation, DevicePolicyChange, ManagementChange},
    refusals::{Fault, Trouble},
    requests::Stage,
};
use shelllist_daemon_core::socket::Refused;
use shelllist_daemon_tokio::frames::refusal;

/// Is told how far an operation is.
pub type OperationProgress = Arc<dyn Fn(Stage) + Send + Sync>;

/// Why something that was begun failed. What is no [`Trouble`] gets a ticket, and the journal
/// has its sentence.
pub(crate) fn fault(error: anyhow::Error) -> Fault {
    match refusal::<Trouble>(error) {
        Refused::Said(why) => Fault::Said(why),
        Refused::Failed { ticket } => Fault::Failed { ticket },
        // No backend says these. They are here so that one that does is not misread.
        Refused::Invalid { .. } => Fault::Said(Trouble::NotTaken),
        Refused::NotDone(_) => Fault::Said(Trouble::Rejected),
        Refused::Unknown(_) => Fault::Said(Trouble::Late),
    }
}

/// A refusal in the words of another method.
pub(crate) fn said_as<E, F>(refused: Refused<E>, word: impl FnOnce(E) -> F) -> Refused<F> {
    match refused {
        Refused::Said(why) => Refused::Said(word(why)),
        Refused::Invalid { field, rule } => Refused::Invalid { field, rule },
        Refused::NotDone(why) => Refused::NotDone(why),
        Refused::Unknown(why) => Refused::Unknown(why),
        Refused::Failed { ticket } => Refused::Failed { ticket },
    }
}

/// The state after a change that was made. That it cannot be read takes nothing back.
pub(crate) fn after(snapshot: Result<Snapshot>) -> After {
    snapshot
        .inspect_err(|error| {
            tracing::warn!(error = %format!("{error:#}"), "the state after a change cannot be read");
        })
        .ok()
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
/// advertised an operation as available.
///
/// What goes wrong in a way that a caller has to know is a [`Trouble`], carried by
/// [`say`](shelllist_daemon_tokio::frames::say). A change that was made is no failure, also if
/// the state after it cannot be read: then there is none in the answer.
pub trait BluetoothBackend: Send + Sync {
    fn subscribe_changes(&self) -> broadcast::Receiver<()>;
    async fn snapshot(&self) -> Result<Snapshot>;
    async fn set_powered(&self, adapter_key: Option<&str>, powered: bool) -> Result<After>;
    /// Here the state is needed: it says which adapters search.
    async fn set_scanning(&self, adapter_key: Option<&str>, enabled: bool) -> Result<Snapshot>;
    async fn adapter_operation(
        &self,
        adapter_key: &str,
        operation: &AdapterOperation,
    ) -> Result<()>;
    async fn update_management(&self, change: &ManagementChange) -> Result<After>;
    async fn update_device_policy(
        &self,
        device_key: &str,
        change: &DevicePolicyChange,
    ) -> Result<After>;
    /// Returns when nothing is under way any more with the device of an operation that was broken
    /// off. It has a limit of its own.
    async fn settled(&self, _device_key: &str) {}
    /// Persist only, without reacquiring the caller-held device gate.
    fn remember_audio_profile(&self, _device_key: &str, _profile_key: &str) -> Result<()> {
        anyhow::bail!("audio profile persistence is unavailable")
    }
    /// Where files for this device go. `waits` is called, once, if something else is being done
    /// with the device and this has to wait for its turn.
    async fn obex_target(
        &self,
        device_key: &str,
        waits: &(dyn Fn() + Send + Sync),
    ) -> Result<ObexTarget>;
    async fn obex_remote(&self, source: &str, destination: &str) -> Result<ObexRemote>;
    async fn device_operation(
        &self,
        device_key: &str,
        operation: &DeviceOperation,
        progress: OperationProgress,
    ) -> Result<After>;
}
