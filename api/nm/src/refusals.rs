//! What a method refuses that only this daemon can refuse, and why an operation failed. What
//! can happen to any call is in [`Refused`], and so is a parameter that breaks a rule.
//!
//! There are no sentences here. The shell writes the words.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::Refused;

use crate::model::{HotspotUnavailableReason, TypedReason, WifiBand};

/// Why NetworkManager, or the daemon for it, did not do what was asked.
///
/// A method that only reads says one of the first six. The others come from what changes
/// something, and from the end of an operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// NetworkManager does not run or does not answer. Later it may.
    NoNetworkManager,
    /// systemd-resolved does not run, and `discovery.services` asks nobody else. It says
    /// this whether NetworkManager runs or not.
    NoResolver,
    /// NetworkManager does not let this user do it.
    NotAllowed,
    /// What was named is not there: a profile, a device, a connection, a network.
    NotFound,
    /// It took longer than there was time for.
    TimedOut,
    /// It is not any more as the caller saw it. Read it again, and ask again.
    Changed,
    /// Somebody ended it on the way.
    Cancelled,
    /// The network needs a secret, and none was given or saved.
    SecretRequired,
    /// The access point did not take the secret.
    WrongPassword,
    /// NetworkManager asked for the secret and got none.
    SecretUnavailable,
    /// This daemon cannot connect with the security of this network.
    AuthNotSupported,
    /// The link stands, and no address came.
    NoAddress,
    /// NetworkManager tried and the connection did not come up.
    NotActivated,
    /// There is a connect to this network already.
    AlreadyConnecting,
    /// The access point takes no password for a while, because the one before was wrong.
    /// This one was not tried.
    RetryLater { after_ms: u64 },
    /// No hotspot can be started now.
    NoHotspot(HotspotUnavailableReason),
    /// The network, or the device, has nothing in this band.
    NoSuchBand {
        requested: WifiBand,
        available: Vec<WifiBand>,
    },
    /// The profile is saved with the change, and the connection that is active goes on
    /// without it.
    SavedNotApplied,
    /// The Wi-Fi device could not be used in all the time there was: Wi-Fi is off, or the
    /// device is not ready yet.
    WifiUnavailable,
}

/// How an operation ended that did not do what it was begun for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub why: Refused<Problem>,
    /// What NetworkManager gave as the reason, if it gave one.
    pub reason: Option<TypedReason>,
}

/// The daemon knows no operation of this name that was begun on this connection. It was
/// never there, it ended too long ago, or it belongs to another connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoOperation {
    NotKnown,
}

/// Why no sign-in page is opened, or why it cannot be said what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPortal {
    /// The connection cannot be asked about.
    Network(Problem),
    /// Nothing is connected that could have such a page.
    NotConnected,
    /// `Automatic` is only for a connect of this connection that led to the page that stands
    /// before the internet now.
    NotProven,
    /// The daemon knows no launch of this name on this connection.
    NotKnown,
    /// Another page is about to be opened.
    Busy,
    /// It was claimed before, or not in time.
    Over,
    /// The connection is another one now, or has no such page any more.
    Changed,
    /// It was not claimed, or it was said before that something else became of it.
    NotClaimed,
    /// The daemon cannot write down that a page is about to be opened, and after a restart
    /// it would open it twice.
    NotRecorded,
}

/// Why an answer to a prompt was not handed on. NetworkManager got nothing, and the prompt is
/// still open, for who sent it and for everyone else who was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotDelivered {
    /// The profile keeps this secret, so an answer for this once needs a connection of its
    /// own, begun with `remember: false`.
    SaveRequired,
    /// The profile has its secrets elsewhere, and has to be moved before NetworkManager can
    /// keep one.
    MigrationRequired,
    /// Not every value that the prompt names is there. An empty one counts as none. A person
    /// who has none says no with `cancel`.
    Incomplete,
}

/// Why there is no page of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoLogs {
    /// The daemon writes its log to this file.
    InFile(String),
    /// Nobody keeps one.
    NotKept,
}
