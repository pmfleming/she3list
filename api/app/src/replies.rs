//! What the daemon answers: the body of a reply, or why it refused.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shelllist_daemon_core::{ApiError, persistence::Persistence};

use crate::API;
use crate::model::{
    ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
};

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Catalog {
        catalog: crate::software::Snapshot,
    },
    Applications {
        applications: ApplicationPage,
    },
    Revision {
        revision: u64,
    },
    History {
        history: ApplicationResourceHistory,
    },
    EnergyOverview {
        energy_overview: ApplicationEnergyOverview,
    },
    Settings {
        settings: Settings,
    },
    Operation {
        operation: OperationResult,
    },
    OperationStatus {
        operation_status: OperationResult,
    },
    Persistence {
        persistence: Persistence,
    },
    Subscribed(Subscribed),
    Cancelled(Cancelled),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Settings {
    pub target_id: String,
    pub category: String,
    pub workspace_id: Option<String>,
    pub new_workspace: bool,
    pub autostart: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    Subscription,
    Operation,
}

/// Why the daemon refused. The framework around it adds codes of its own, such as
/// `request-too-large` and `rejected-before-dispatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    ValidationError,
    DaemonUnavailable,
    UnsupportedMethod,
    OperationFailed,
    StaleState,
    RequestNotFound,
    UnsupportedStream,
    SubscriptionUnavailable,
    /// It may have been done, and nobody knows. The framework says the same when an answer
    /// does not come. Read the state before anything is repeated.
    OutcomeUnknown,
}

impl ErrorCode {
    pub const ALL: &[Self] = &[
        Self::ValidationError,
        Self::DaemonUnavailable,
        Self::UnsupportedMethod,
        Self::OperationFailed,
        Self::StaleState,
        Self::RequestNotFound,
        Self::UnsupportedStream,
        Self::SubscriptionUnavailable,
        Self::OutcomeUnknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ValidationError => "validation-error",
            Self::DaemonUnavailable => "daemon-unavailable",
            Self::UnsupportedMethod => "unsupported-method",
            Self::OperationFailed => "operation-failed",
            Self::StaleState => "stale-state",
            Self::RequestNotFound => "request-not-found",
            Self::UnsupportedStream => "unsupported-stream",
            Self::SubscriptionUnavailable => "subscription-unavailable",
            Self::OutcomeUnknown => "outcome-unknown",
        }
    }

    /// `None` for a code of the framework, or of a newer daemon.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == code)
    }
}

/// The answer to a cancelled subscription or operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cancelled {
    pub cancelled: String,
    pub kind: RequestKind,
}

/// The answer to a subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: Subscription,
}

/// A reply as it is sent, with sorted keys.
pub fn success(reply: Reply) -> Value {
    shelllist_daemon_core::success(
        API,
        serde_json::to_value(reply).expect("serializable app-api reply"),
    )
}

/// A refusal as it is sent.
pub fn error(code: ErrorCode, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(
        API,
        ApiError::new(code.as_str(), message).with_retryable(false),
    )
}
