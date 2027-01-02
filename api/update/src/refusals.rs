//! What a method refuses that only it can refuse. What can happen to any call is in
//! [`Refused`](shelllist_daemon_core::socket::Refused), and so is a parameter that breaks a
//! rule.
//!
//! There are no sentences here. The shell writes the words.
use crate::building::Power;
use serde::{Deserialize, Serialize};

/// Why there is no page of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoHistory {
    /// There are other runs by now. Begin again without a cursor.
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoLog {
    /// The history does not have the run any more.
    NotKept,
    /// The journal says nothing, or this person may not read it.
    Unreadable,
    /// An update was installed, and the run is known again after the restart. See
    /// [`UpdateState::awaits_restart`](crate::overview::UpdateState::awaits_restart).
    AwaitsRestart,
}

/// Why root's side did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoWorker {
    /// It is not there, or this person may not speak to it.
    NotReached,
    /// It is from another build. That is so after an installation that changed the api, until
    /// the next start of everything:
    /// [`UpdateState::awaits_restart`](crate::overview::UpdateState::awaits_restart) says the
    /// same.
    OtherBuild,
    /// It was asked and said nothing in time.
    Silent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoGenerations {
    /// The list is another one by now. Ask again from the first page.
    Changed,
    /// This system was removed.
    NotKept,
    Worker(NoWorker),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoPolicy {
    /// The running system does not have this path any more.
    NotInstalled,
    Worker(NoWorker),
}

/// Why a policy is as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotSaved {
    /// An installation is under way.
    Deploying,
    /// Somebody else changes one, or the tool is being updated.
    Busy,
    /// It is not as it was at `expected_revision`.
    Changed,
    /// Nobody configured this package.
    NotConfigured,
    /// The configuration does not allow this source for it.
    SourceNotAllowed,
    /// There is no such release, or an AI tool was to be pinned to another one than the
    /// installed.
    NoSuchRelease,
    NothingInstalled,
    /// A background build runs, and turning `in_background` off would stop it. Show the
    /// warning. Whoever goes on after it asks again, with
    /// [`StopWarning::Accepted`](crate::building::StopWarning::Accepted). Until then
    /// everything stays as it is.
    BuildRuns,
    /// The background build could not be stopped. It goes on, and the setting stays as it was.
    NotStopped,
    /// This person is not the one whose system it is.
    NotYours,
    Worker(NoWorker),
}

/// Why nothing can be updated now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhyNot {
    /// An earlier change was interrupted.
    NeedsRecovery,
    /// Nothing was rebuilt and approved yet.
    NoBaseline,
    BaselineUnreadable,
    /// The last rebuild did not write down what it installed.
    SourcesNotRecorded,
    SourcesUnavailable,
    SystemUnreadable,
    /// What runs is not what the last rebuild approved.
    OtherSystem,
    NextBootUnreadable,
    /// The next boot would start something else than what runs.
    OtherNextBoot,
    LockUnreadable,
    /// `flake.lock` is not as the last rebuild left it.
    LockChanged,
}

/// Why root did not begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotStarted {
    /// A rebuild or an update is under way.
    Running,
    Blocked(WhyNot),
    /// The plan is not what is pending now. Read it again, and let the person decide again.
    Changed,
    NothingToRecover,
    /// What runs is what was started, so there is nothing to start again for.
    RebootNotNeeded,
    /// The computer is not on mains power, and the person has not chosen to build on battery
    /// too. Show the warning. Whoever goes on after it asks again, with
    /// [`PowerWarning::Accepted`](crate::building::PowerWarning::Accepted).
    NotOnMains {
        power: Power,
    },
    /// The battery is low. Nothing is built on it, also not after the warning.
    BatteryLow,
    /// It was tried, and the system did not take it.
    NotTaken,
    /// This person is not the one whose system it is.
    NotYours,
    Worker(NoWorker),
}
