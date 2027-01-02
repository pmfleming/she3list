//! What is under way: operations on devices, searches, prompts of a pairing, and files.
//!
//! Every event is a whole state, and nothing is an event alone. So whoever comes late or has
//! missed something knows as much as the others.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Secret;

use crate::{model::Snapshot, params::DeviceOperationKind, refusals::Fault};

/// Something is done with a device. Only the connection that began it is told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub request_id: String,
    /// Grows by one with each change of this operation, from 1. Readers may miss some.
    pub revision: u64,
    pub device_key: String,
    pub kind: DeviceOperationKind,
    pub stage: Stage,
    /// The state after it, once completed. `None` also then, if it could not be read. In
    /// [`Operations`] there is none: that is a list, and would have it with each of them.
    pub snapshot: Option<Arc<Snapshot>>,
}

/// How far an [`Operation`] is. It passes only those it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Queued,
    Running,
    PoweringOn,
    Pairing,
    Trusting,
    Connecting,
    ResolvingServices,
    WaitingForAudio,
    /// An account key of Fast Pair has nowhere to go: the keyring is locked or away, see
    /// [`Snapshot::keyring`].
    WaitingForKeyring,
    Completed,
    /// What was done until then is not undone.
    Cancelled,
    /// What was done until then is not undone.
    Failed(Fault),
}

impl Stage {
    /// Whether nothing more comes.
    #[must_use]
    pub const fn is_over(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed(_))
    }
}

/// A search for devices. It belongs to the connection that began it, which alone can stop it.
/// Everybody sees that there is one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scan {
    pub request_id: String,
    /// `None`: on every adapter that is on.
    pub adapter_key: Option<String>,
    /// How long it goes on, counted from its begin.
    pub timeout_ms: u64,
    pub state: ScanState,
    /// The state when it had begun, and the one after it. In a list of searches there is none.
    pub snapshot: Option<Arc<Snapshot>>,
}

/// Searches that were stopped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScansStopped {
    /// As they ended.
    pub scans: Vec<Scan>,
    /// The state after that. `None`: they are stopped, and it could not be read.
    pub after: Option<Arc<Snapshot>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScanState {
    Searching,
    /// Its time was over.
    Completed,
    /// It was stopped, or its connection ended.
    Cancelled,
    /// Its time was over, and BlueZ did not end it, or the adapter or BlueZ had gone. If it may
    /// still go on, the daemon tries again for a while.
    Failed(Fault),
}

impl ScanState {
    /// Whether nothing more comes.
    #[must_use]
    pub const fn is_over(self) -> bool {
        !matches!(self, Self::Searching)
    }
}

/// The questions and the numbers of the pairings. See [the crate](crate#pairing) for who is
/// told and who may answer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Prompts {
    /// Show all of these, and nothing else.
    pub open: Vec<Arc<Prompt>>,
    /// The last [`MOST_ENDED`] that are over, the newest at the end.
    pub ended: Vec<EndedPrompt>,
}

/// So many of each kind stay in a list after their end.
pub const MOST_ENDED: usize = 8;

/// So many operations on devices go on at once at most: of everybody, and of one program with all
/// its connections. One more is refused as `NotDone::Busy`. The last quarter is for programs that
/// have none under way: a few that have many shut nobody out.
///
/// Each waits for an answer of BlueZ, and a system bus lets one connection wait for 128.
pub const MOST_OPERATIONS: usize = 64;
pub const MOST_OPERATIONS_OF_ONE: usize = 16;
/// The same for searches.
pub const MOST_SEARCHES: usize = 64;
pub const MOST_SEARCHES_OF_ONE: usize = 16;
/// The same for files that are sent.
pub const MOST_SENT: usize = 256;
pub const MOST_SENT_OF_ONE: usize = 64;
/// So many files wait for an answer or come in at once at most: from everywhere, and from one
/// device. One more is refused to the device. Nobody is asked, and the list of files has one that
/// failed as [`Busy`](crate::refusals::Trouble::Busy): one for each device, and the last of them.
pub const MOST_COMING: usize = 32;
pub const MOST_COMING_OF_ONE: usize = 8;

#[derive(Debug, Serialize, Deserialize)]
pub struct Prompt {
    pub request_id: String,
    pub device_key: String,
    pub asks: Asks,
    /// How long the daemon waits for an answer. `None`: there is nothing to answer.
    pub timeout_ms: Option<u64>,
}

/// What a prompt asks for or shows.
#[derive(Debug, Serialize, Deserialize)]
pub enum Asks {
    /// Answer with a text of 1 to 16 bytes, without control characters.
    PinCode,
    /// Answer with a number of up to six digits.
    Passkey,
    /// Does the other device show the same number?
    Confirmation { number: Secret<String> },
    /// May the device pair?
    Authorization,
    /// May the device use the service with this UUID?
    ServiceAuthorization { service: String },
    /// To be typed on the other device. Nothing to answer.
    DisplayPin { pin: Secret<String> },
    /// The same, with how many digits were typed there so far.
    DisplayPasskey {
        passkey: Secret<String>,
        entered: u16,
    },
}

impl Asks {
    #[must_use]
    pub const fn kind(&self) -> PromptKind {
        match self {
            Self::PinCode => PromptKind::PinCode,
            Self::Passkey => PromptKind::Passkey,
            Self::Confirmation { .. } => PromptKind::Confirmation,
            Self::Authorization => PromptKind::Authorization,
            Self::ServiceAuthorization { .. } => PromptKind::ServiceAuthorization,
            Self::DisplayPin { .. } => PromptKind::DisplayPin,
            Self::DisplayPasskey { .. } => PromptKind::DisplayPasskey,
        }
    }
}

/// [`Asks`] without what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptKind {
    PinCode,
    Passkey,
    Confirmation,
    Authorization,
    ServiceAuthorization,
    DisplayPin,
    DisplayPasskey,
}

/// A prompt that is over. Nothing secret is left of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedPrompt {
    pub request_id: String,
    pub device_key: String,
    pub kind: PromptKind,
    pub reason: PromptEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptEnd {
    Accepted,
    Rejected,
    /// What was shown is not needed any more.
    NotNeeded,
    TimedOut,
    /// BlueZ took the question back.
    CancelledByBluez,
    BluezAway,
}

/// A file that is sent, or that somebody wants to send here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub request_id: String,
    pub direction: Direction,
    pub device_key: String,
    /// Only of a file that comes in.
    pub device_name: Option<String>,
    pub file_name: String,
    pub media_type: Option<String>,
    pub state: FileState,
    /// In bytes, as `size`.
    pub transferred: u64,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Outgoing,
    Incoming,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileState {
    /// May it come in? The daemon waits this long for an answer.
    Asked {
        timeout_ms: u64,
    },
    /// Something else is being done with the device. The file is sent after that.
    Waiting,
    /// `obexd` has it.
    Queued,
    Active,
    Suspended,
    Completed,
    /// Also one that was not accepted.
    Cancelled,
    Failed(Fault),
}

impl FileState {
    /// Whether nothing more comes.
    #[must_use]
    pub const fn is_over(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed(_))
    }
}

/// Whether files can be sent and received.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileService {
    /// `obexd`, the program of BlueZ for files, answers. So files can be sent, and it can be
    /// watched and stopped.
    pub available: bool,
    /// The daemon asks about files that come in. It does not, unless its environment says so.
    pub asks: bool,
}

/// All that is under way.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Requests {
    /// Only those that were begun on this connection.
    pub operations: Operations,
    /// Those of everybody, as the stream has them.
    pub scans: Vec<Scan>,
    pub pairing: Prompts,
    pub files: Vec<File>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Operations {
    pub active: Vec<Operation>,
    /// The last [`MAX_ENDED_OPERATIONS`](crate::MAX_ENDED_OPERATIONS) that ended, for
    /// [`OPERATION_RETENTION_SECONDS`](crate::OPERATION_RETENTION_SECONDS).
    pub recent: Vec<Operation>,
}
