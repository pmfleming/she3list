//! When an update is built: what the person has chosen, what the computer runs on, and what
//! became of the build that nobody has pressed for.
use serde::{Deserialize, Serialize};

/// What the person has chosen. Root keeps it. Both are off until somebody turns them on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildSettings {
    /// Build what a check has found, so that an update finds it built. It is not installed.
    pub in_background: bool,
    /// Also on battery. Without it a build in the background waits for mains power and begins
    /// when that comes, and a person who presses "Update" is warned first: see
    /// [`PowerWarning`].
    pub on_battery: bool,
}

/// What the computer runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Power {
    /// Also where there is no battery.
    Mains,
    Battery,
    /// Nobody says it, or UPower says nothing of the battery. It is taken for the battery.
    Unknown,
}

/// Whether the battery is low, as the system itself calls it. There is no percentage of ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Battery {
    /// Or there is none.
    Enough,
    /// Nothing is built on it, and a build that runs on it is stopped.
    Low,
    /// UPower does not answer. Mains power counts as [`Power::Unknown`] then. A build that runs
    /// is not stopped for that.
    Unknown,
}

/// What a person who presses "Update" has been told about the power.
///
/// It is no `bool`, so that nobody says [`Accepted`](Self::Accepted) by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerWarning {
    /// Nothing. Root refuses with [`NotOnMains`](crate::refusals::NotStarted::NotOnMains)
    /// where the person has to be warned first.
    NotShown,
    /// The warning was shown after such a refusal, and the person goes on.
    Accepted,
}

/// What the person wants from now on, and what they know of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildChange {
    pub settings: BuildSettings,
    pub warning: StopWarning,
}

/// What a person who turns `in_background` off has been told about the build that runs.
///
/// It is another type than [`PowerWarning`], so that neither can be given for the other. Where
/// nothing would be stopped it means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopWarning {
    /// Nothing. Root refuses with [`BuildRuns`](crate::refusals::NotSaved::BuildRuns) where the
    /// person has to be warned first.
    NotShown,
    /// The warning was shown after such a refusal, and the person goes on.
    Accepted,
}

/// What is kept from now on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildsSaved {
    pub settings: BuildSettings,
    /// The background build that ran was told to end. What became of it is in
    /// [`UpdateState::background`](crate::overview::UpdateState::background), a moment later.
    pub stops: bool,
}

/// The build that the computer began by itself last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundBuild {
    pub plan: String,
    pub state: BuildState,
    /// Of this state.
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildState {
    /// It goes on, or it was cut short and is begun again.
    Begun,
    /// An update finds it built.
    Built,
    /// It is not tried again by itself.
    Failed { why: String },
    /// It was stopped because the battery became low. It is begun again on mains power.
    BatteryLow,
    /// The person turned `in_background` off while it ran, or after it was cut short. It is
    /// begun again when they turn that on.
    Stopped,
}
