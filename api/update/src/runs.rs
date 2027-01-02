//! What an update did: the job, the run in the history, and how it ended.
//!
//! The worker also stores these as JSON, and must go on reading them. A change of a name here
//! is a change of its state.
use serde::{Deserialize, Serialize};

/// Makes an enum whose names are the same on disk, in the journal and in a search.
macro_rules! named {
    ($(#[$about:meta])* $name:ident { $($(#[$each:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $name { $($(#[$each])* #[serde(rename = $text)] $variant),+ }
        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use named;

named!(
    /// Which part of the work a job belongs to. Each has one job at a time.
    Lane {
        System => "system",
        AiTools => "ai-tools",
        /// The check whether the AI tools were looked at recently.
        AiToolsStale => "ai-tools-stale",
    }
);

named!(Phase {
    Starting => "starting", Checking => "checking", Building => "building",
    Verifying => "verifying", Staging => "staging", Staged => "staged",
    Recovering => "recovering", Approved => "approved", Blocked => "blocked",
    Queued => "queued", Ready => "ready", Current => "current",
    Activated => "activated", Available => "available", Skipped => "skipped", Stale => "stale",
});

named!(JobState {
    Running => "running", Completed => "completed", Interrupted => "interrupted",
    Failed => "failed",
    /// The build was stopped because the battery became low. Nothing was changed, and it is no
    /// failure.
    BatteryLow => "battery-low",
});

named!(
    /// What became of a run. Only an actual change is [`Activated`](Self::Activated).
    Outcome {
        Running => "running",
        /// It ended without saying how.
        Interrupted => "interrupted",
        /// It was stopped because the battery became low, before anything was changed.
        BatteryLow => "battery-low",
        /// Something changed, and something failed.
        Partial => "partial",
        Failed => "failed",
        Blocked => "blocked",
        /// Chosen for the next boot, and not running.
        Staged => "staged",
        Activated => "activated",
        Ready => "ready",
        Available => "available",
        Queued => "queued",
        Skipped => "skipped",
        Approved => "approved",
        /// Nothing had to change.
        Current => "current",
        Completed => "completed",
    }
);

impl Outcome {
    /// Somebody should look at it.
    #[must_use]
    pub const fn is_problem(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Partial | Self::Blocked | Self::Interrupted
        )
    }
}

/// One run of the worker, as it wrote it down itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStatus {
    pub schema_version: u32,
    pub id: String,
    pub operation: String,
    pub status: JobState,
    pub phase: Phase,
    pub started_at: u64,
    pub updated_at: u64,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub pid: u32,
    pub boot_id: String,
    pub process_start: String,
    pub error: Option<String>,
}

/// Who tells the person about a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationOwner {
    #[default]
    Legacy,
    Desktop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentResult {
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub changed: bool,
    pub phase: String,
    pub error: Option<String>,
    /// Names a problem, so that the same one is told once.
    pub incident: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub schema_version: u32,
    pub lane: Lane,
    pub notification_owner: NotificationOwner,
    pub job: JobStatus,
    pub components: Vec<ComponentResult>,
}

impl RunRecord {
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        let changed = || self.components.iter().any(|it| it.changed);
        match self.job.status {
            JobState::Running => Outcome::Running,
            JobState::Interrupted => Outcome::Interrupted,
            JobState::BatteryLow => Outcome::BatteryLow,
            JobState::Failed if changed() => Outcome::Partial,
            JobState::Failed => Outcome::Failed,
            JobState::Completed => match self.job.phase {
                Phase::Blocked | Phase::Stale => Outcome::Blocked,
                Phase::Staged => Outcome::Staged,
                Phase::Activated if self.lane == Lane::System || changed() => Outcome::Activated,
                Phase::Ready => Outcome::Ready,
                Phase::Available => Outcome::Available,
                Phase::Queued => Outcome::Queued,
                Phase::Skipped => Outcome::Skipped,
                Phase::Approved => Outcome::Approved,
                Phase::Current | Phase::Activated => Outcome::Current,
                _ => Outcome::Completed,
            },
        }
    }
}

/// The name of a run is a name, and never a path or an argument.
#[must_use]
pub fn valid_run_id(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.len() <= 160
        && id
            .bytes()
            .all(|it| it.is_ascii_alphanumeric() || it == b'-')
}
