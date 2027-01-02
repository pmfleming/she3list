//! What a method refuses that only it can refuse, and why something that was begun failed.
//! What can happen to any call is in
//! [`Refused`](shelllist_daemon_core::socket::Refused), and so is a parameter that breaks a
//! rule.
//!
//! There are no sentences here. The shell writes the words.
use serde::{Deserialize, Serialize};

/// Why BlueZ, or the daemon for it, did not do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trouble {
    /// It took too long. BlueZ may still do it.
    Late,
    /// The adapter or the device is not there any more.
    NotThere,
    /// BlueZ or the device said no.
    Rejected,
    /// BlueZ is not there, or not ready. The daemon goes on looking for it. What BlueZ was doing
    /// when it went away may be done.
    BluezAway,
    /// Too much is asked of BlueZ at once, and the bus did not take this step. The step was not
    /// done; what came before it in the same operation stays done. Try again.
    Busy,
    /// BlueZ does not take this value.
    NotTaken,
    /// The adapter is off, and may not be switched on for this.
    PoweredOff,
    /// A switch on the machine holds the radio off.
    HardwareSwitch,
    /// The device has to be paired first.
    NotPaired,
    /// The device is blocked.
    Blocked,
    /// The controls of Fast Pair are switched off for this device.
    ControlsOff,
    /// The device has no such control, or does not offer it now.
    NoControl,
    /// Only within a minute after the device was paired. Pair it again.
    NotJustPaired,
    /// The device has an account key already.
    HasKey,
    /// The keyring has more than one account key for the device, and none is used. Remove the
    /// device and pair it again: that deletes all of them.
    SeveralKeys,
    /// The keyring is open, and the key of this device in it is locked by itself. So it can be
    /// neither used nor deleted, and the device cannot be removed.
    KeyLocked,
    /// The daemon knows no public key for this model.
    NoMetadata,
    /// The keyring is not there, or does not answer. A new key has nowhere to go, and nobody can say
    /// whether it has one of this device. Nothing was given to the device, and it was not removed.
    KeyringAway,
    /// The same with a keyring that is locked. Open it, and try again.
    KeyringLocked,
}

/// Why something that was begun failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    Said(Trouble),
    /// In a way that there is no word for. The journal has the rest beside this ticket.
    Failed {
        ticket: u64,
    },
}

/// Why an operation was not begun.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotBegun {
    /// Something is being done with this device already.
    DeviceBusy,
}

/// Why the keyring was not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotOpened {
    /// The window of the keyring is closed, and the keyring is locked as before.
    Dismissed,
    /// Nobody answered the window, and the daemon has taken it away again.
    Late,
    /// There is no keyring, it went away, or it does not answer.
    Away,
}

/// Why there is no search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoScan {
    Said(Trouble),
    /// BlueZ took it, and then no adapter was searching.
    NotSearching,
}

/// The daemon knows nothing of this name that is under way for whoever asks. It was never
/// there, it is over, it is too long ago, or it belongs to another connection. This says
/// nothing of what became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoRequest {
    NotKnown,
}

/// Why no file is being sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSent {
    Said(Trouble),
    /// There is no such file, or the daemon may not read it.
    NoFile,
    /// It is a folder, or something else that is no file.
    NotAFile,
    /// The program of BlueZ that sends files is not there.
    ObexAway,
}

/// Why nothing was done about the sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoSound {
    /// PipeWire is not there.
    Away,
    /// The device has no such profile or endpoint now.
    NotAvailable,
}
