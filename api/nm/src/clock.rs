//! Which of two states is the newer one.
//!
//! What is wrong with a number or a name here is found when it is read: a message with one is
//! no message. So nobody who has a state has to look whether its revision can be one.
use std::{error, fmt, num::NonZeroU64};

use serde::{Deserialize, Serialize};

/// Counts what was told, from 1. Neither 0 nor what is more than [`Revision::MAX`] is one.
///
/// It never starts again by itself. Where a count comes to its end, a new [`Epoch`] begins,
/// or what was counted has failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct Revision(NonZeroU64);

impl Revision {
    pub const FIRST: Self = Self(NonZeroU64::MIN);
    /// The contract of the Wi-Fi status has this limit: `2^53 - 1`.
    pub const MAX: Self = match Self::new((1 << 53) - 1) {
        Some(most) => most,
        None => Self::FIRST,
    };

    #[must_use]
    pub const fn new(number: u64) -> Option<Self> {
        match NonZeroU64::new(number) {
            Some(number) if number.get() < 1 << 53 => Some(Self(number)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// The one after it. There is none after the last.
    #[must_use]
    pub const fn next(self) -> Option<Self> {
        Self::new(self.get() + 1)
    }
}

impl From<Revision> for u64 {
    fn from(revision: Revision) -> Self {
        revision.get()
    }
}

impl TryFrom<u64> for Revision {
    type Error = NoClock;

    fn try_from(number: u64) -> Result<Self, NoClock> {
        Self::new(number).ok_or(NoClock::Revision)
    }
}

/// Names one count of revisions. Those of two epochs cannot be compared. It is never empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Epoch(String);

impl Epoch {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Epoch> for String {
    fn from(epoch: Epoch) -> Self {
        epoch.0
    }
}

impl TryFrom<String> for Epoch {
    type Error = NoClock;

    fn try_from(name: String) -> Result<Self, NoClock> {
        if name.is_empty() {
            return Err(NoClock::Epoch);
        }
        Ok(Self(name))
    }
}

/// What of a state cannot say when it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoClock {
    Revision,
    Epoch,
}

impl fmt::Display for NoClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Revision => "a revision is from 1 to 2^53 - 1",
            Self::Epoch => "an epoch has a name",
        })
    }
}

impl error::Error for NoClock {}
