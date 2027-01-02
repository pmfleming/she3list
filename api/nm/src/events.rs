//! What the streams tell.
//!
//! Every event of a stream is a whole state: whoever missed some begins again with the one
//! that holds now. Where a stream tells of things that happen, its state says what there is
//! to know of them without having heard the others.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::{
    clock::{Epoch, Revision},
    model::{
        ConnectCandidateInfo, ConnectFailureReason, ConnectPhase, ConnectResult,
        ConnectTargetIdentity, DeviceStatisticsSample, HotspotStartResult, NetworkConnectPrompt,
        NetworkEntry, NetworkHealthEvent, NetworkSnapshotMetadata, VpnActivationResult, WifiBand,
        WifiBandSelectionResult,
    },
    refusals::Failure,
    words::words,
};

/// What changed since the last event.
///
/// Apply it only to the networks of `base_revision` in the same epoch. That always fits: a
/// watch begins with `initial`, and so does what comes after something was missed, and what
/// comes when the revisions of an epoch are used up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworksDelta {
    pub added: Vec<NetworkEntry>,
    pub removed: Vec<NetworkEntry>,
    pub changed: Vec<NetworkEntry>,
    pub snapshot: NetworkSnapshotMetadata,
    /// `added` has all networks: forget those you have.
    pub initial: bool,
    pub epoch: Epoch,
    /// `None` with `initial`.
    pub base_revision: Option<Revision>,
    pub revision: Revision,
}

/// `wifi.networks`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NetworksNews {
    /// Nothing can be read yet: NetworkManager does not run. Only a watch begins with this.
    Unavailable,
    Changed(NetworksDelta),
}

/// A scan. `warning` says why NetworkManager did not scan, when what it knew before is
/// good enough for the caller.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScanProgress {
    Scanning {
        warning: Option<Failure>,
    },
    Complete {
        warning: Option<Failure>,
        /// The access points that were found. A network can have more than one.
        access_points: usize,
        networks: Vec<NetworkEntry>,
        snapshot: NetworkSnapshotMetadata,
    },
    Failed(Failure),
    Cancelled,
}

/// A connect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectProgress {
    /// Grows with each of these, from the first. The end has the highest, and never changes.
    pub revision: Revision,
    pub target: ConnectTargetIdentity,
    pub step: ConnectStep,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConnectStep {
    /// It waits for its turn.
    Accepted,
    Connecting {
        phase: ConnectPhase,
        candidate: Option<ConnectCandidateInfo>,
        /// Why the access point before this one failed.
        previous_reason: Option<ConnectFailureReason>,
    },
    Connected(Box<ConnectResult>),
    Failed(Box<ConnectFailed>),
    Cancelled {
        /// It took longer than a connect may, and the daemon ended it.
        timed_out: bool,
    },
    /// NetworkManager went away, or began anew, before it came to an end. Nobody cancelled it,
    /// and the daemon does not know what became of it: read how things are now.
    Lost,
}

impl ConnectStep {
    pub const fn is_over(&self) -> bool {
        matches!(
            self,
            Self::Connected(_) | Self::Failed(_) | Self::Cancelled { .. } | Self::Lost
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectFailed {
    pub reason: Option<ConnectFailureReason>,
    pub failure: Failure,
    pub attempt: Attempt,
}

/// How far a connect came that failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Attempt {
    /// NetworkManager was asked. What to ask the person is in the result.
    Tried(Box<ConnectResult>),
    /// It ended before that.
    NotTried {
        recovery_prompt: Option<Box<NetworkConnectPrompt>>,
    },
}

impl ConnectFailed {
    /// What to ask the person before it is tried again.
    pub fn recovery_prompt(&self) -> Option<&NetworkConnectPrompt> {
        match &self.attempt {
            Attempt::Tried(result) => result.recovery_prompt.as_ref(),
            Attempt::NotTried { recovery_prompt } => recovery_prompt.as_deref(),
        }
    }
}

/// The change of the band of a saved profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandProgress {
    /// The saved profile.
    pub path: String,
    pub requested_band: WifiBand,
    pub step: BandStep,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BandStep {
    Preparing,
    Applying,
    Selected(Box<WifiBandSelectionResult>),
    Failed(Failure),
    Cancelled {
        /// The change was complete when it was cancelled, and stays. Otherwise it was
        /// undone.
        applied: bool,
    },
}

/// The transfer of a device, for as long as the operation runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatisticsProgress {
    pub device_path: String,
    pub device_iface: String,
    pub interval_ms: u32,
    pub step: StatisticsStep,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StatisticsStep {
    /// The first sample is not there yet.
    Waiting,
    Sampled(DeviceStatisticsSample),
    Failed(Failure),
    /// The only end that is no failure.
    Cancelled,
}

/// The start of a hotspot. Only the connection that began it hears of it.
#[derive(Debug, Serialize, Deserialize)]
pub enum HotspotProgress {
    Preparing,
    Activating,
    /// It has the passphrase.
    Started(Box<HotspotStartResult>),
    Failed(Failure),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VpnProgress {
    Preparing,
    Activating,
    Connected(Box<VpnActivationResult>),
    Failed(Failure),
    Cancelled,
}

words! {
    /// Why nobody needs to answer a prompt any more.
    PromptRetired {
        Expired = "expired",
        /// NetworkManager ended the activation that needed it.
        ActivationFinished = "activation-finished",
    }
}

/// `wifi.secret`: NetworkManager needs a secret, and a person has to be asked. None of these
/// has a secret. See [the crate](crate#prompts-for-secrets).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SecretEvent {
    /// From now on this connection is asked. `open` is what it was asked already and can
    /// still answer: nothing at the beginning of a watch, and after something was missed
    /// every prompt that it has to show. What is not in there is to be closed.
    Watching {
        open: Vec<SecretPrompt>,
    },
    Requested(SecretPrompt),
    /// Close the prompt. Everyone who was asked is told, and once. Without a reason a person
    /// said no, NetworkManager withdrew or replaced it, or had no use for the answer.
    Cancelled {
        request_id: String,
        reason: Option<PromptRetired>,
    },
    /// NetworkManager has the answer. Whether it is right shows the connect.
    Delivered {
        request_id: String,
    },
    /// Whether NetworkManager also saved it, when that was asked for.
    Persistence {
        request_id: String,
        stored: bool,
        connection_path: String,
        storage_provider: Cow<'static, str>,
    },
}

/// What to ask, and until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPrompt {
    /// Names the prompt in every event about it, and in its answer.
    pub request_id: String,
    pub connection_path: String,
    /// For example `802-11-wireless-security`, `802-1x` or `vpn`.
    pub setting_name: String,
    /// What NetworkManager says beside it.
    pub hints: Vec<String>,
    /// The names of the values it wants.
    pub secret_keys: Vec<String>,
    /// The one that `password` of an answer fills.
    pub primary_secret_key: Option<String>,
    /// As NetworkManager gave them; `flag_details` has the same in words.
    pub flags: u32,
    pub flag_details: SecretPromptFlags,
    /// The names come from a VPN plugin, not from a list that this daemon knows.
    pub plugin_defined_secret_names: bool,
    /// An answer may have `save: true`.
    pub save_supported: bool,
    /// An answer must have it.
    pub save_required: bool,
    pub storage_provider: Cow<'static, str>,
    pub migration_required: bool,
    /// What is left of the time to answer.
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPromptFlags {
    pub allow_interaction: bool,
    /// What it had was wrong.
    pub request_new: bool,
    pub user_requested: bool,
    pub wps_pbc: bool,
    pub only_system: bool,
    pub no_errors: bool,
}

/// `network.health`: changes of state that NetworkManager gave a reason for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HealthNews {
    /// The watch begins, or something was missed. How things are now is in
    /// `network.inventory`.
    Listening,
    Changed(Box<NetworkHealthEvent>),
}
