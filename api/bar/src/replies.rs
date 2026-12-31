//! What every answer has around it, and why a daemon refuses.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shelllist_daemon_core::{
    ApiError, ExecutionMode, MethodPolicy, Sensitivity, WireError, read_body,
};

use crate::{
    API, Snapshot,
    snapshot::by_key,
    stream::{self, Stream},
};

macro_rules! codes {
    ($($(#[$doc:meta])* $variant:ident = $code:literal,)+) => {
        /// Why a daemon refused. The framework around it adds codes of its own, such as
        /// `request-too-large` and `rejected-before-dispatch`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode {
            $($(#[$doc])* $variant,)+
        }
        impl ErrorCode {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $code),+ }
            }
        }
    };
}

codes! {
    ValidationError = "validation-error",
    UnsupportedMethod = "unsupported-method",
    UnsupportedStream = "unsupported-stream",
    SubscriptionUnavailable = "subscription-unavailable",
    RequestNotFound = "request-not-found",
    /// The method belongs to a connection, and the caller has none.
    OwnerRequired = "owner-required",
    /// This program does not have the part that the method is for.
    UnsupportedDomain = "unsupported-domain",
    MediaOperationFailed = "media-operation-failed",
    AudioOperationFailed = "audio-operation-failed",
    BrightnessOperationFailed = "brightness-operation-failed",
    /// Of every method about places, also when its parameters are wrong.
    LocationError = "location-error",
    /// Of every method `agenda.*`, also when its parameters are wrong.
    AgendaError = "agenda-error",
    /// The state could not be read after a change that may have been made.
    BatteryRefreshFailed = "battery-refresh-failed",
    BatteryConfigFailed = "battery-config-failed",
    BatteryStateFailed = "battery-state-failed",
    BatteryUnavailable = "battery-unavailable",
    BatteryNotPlugged = "battery-not-plugged",
    BatteryProtectionUnsupported = "battery-protection-unsupported",
    BatteryOperationUnsupported = "battery-operation-unsupported",
    BatteryOperationActive = "battery-operation-active",
    BatteryOperationInactive = "battery-operation-inactive",
    BatteryOperationFailed = "battery-operation-failed",
    PowerProfileOperationFailed = "power-profile-operation-failed",
    PowerSleepOperationFailed = "power-sleep-operation-failed",
    KeepAwakeFailed = "keep-awake-failed",
    AutomaticSleepFailed = "automatic-sleep-failed",
    SleepPolicyFailed = "sleep-policy-failed",
    CriticalBatteryPolicyFailed = "critical-battery-policy-failed",
    CriticalBatteryCancelFailed = "critical-battery-cancel-failed",
    /// Of `displayLayout.*` and `displayProfiles.set`, also when the parameters are wrong.
    DisplayLayoutFailed = "display-layout-failed",
    /// Of `displayFocus.*`, also when the parameters are wrong.
    DisplayFocusFailed = "display-focus-failed",
    DisplayPolicyFailed = "display-policy-failed",
    OperationActive = "operation-active",
    OperationNotFound = "operation-not-found",
    /// It may have been done or not. Read the state before trying again.
    OutcomeUnknown = "outcome-unknown",
    ActivityQueryFailed = "activity-query-failed",
    TodoCreateFailed = "todo-create-failed",
    TodoCompleteFailed = "todo-complete-failed",
    TodoDeleteFailed = "todo-delete-failed",
    /// Another program has the notifications.
    NativeNotificationsRequired = "native-notifications-required",
    NotificationNotFound = "notification-not-found",
    NotificationActionNotFound = "notification-action-not-found",
    NotificationOperationFailed = "notification-operation-failed",
    NotificationPolicyFailed = "notification-policy-failed",
    NotificationSnoozeFailed = "notification-snooze-failed",
    NotificationDeleteFailed = "notification-delete-failed",
    NotificationHistoryFailed = "notification-history-failed",
    HistoryQueryInvalid = "history-query-invalid",
    /// Something came or went since the page before. Begin again.
    HistoryCursorStale = "history-cursor-stale",
    /// Try again.
    HistoryBusy = "history-busy",
    HistoryUnavailable = "history-unavailable",
}

impl ErrorCode {
    /// `None` for a code of the framework, of a newer daemon, or of a method that is not
    /// declared here yet.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|it| it.as_str() == code)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub id: String,
}

/// The answer to a subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscription: Subscription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestKind {
    Subscription,
}

/// The answer to a cancelled subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cancelled {
    pub cancelled: String,
    pub kind: RequestKind,
}

/// The limits of a method that changes something. One of a domain runs at a time.
pub(crate) const fn effect(domain: &'static str) -> MethodPolicy {
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, domain)
}

/// A reply as it is sent, with sorted keys.
pub fn success(body: impl Serialize) -> Value {
    shelllist_daemon_core::success(
        API,
        serde_json::to_value(body).expect("serializable bar-api reply"),
    )
}

/// A refusal as it is sent.
pub fn error(code: ErrorCode, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(API, ApiError::new(code.as_str(), message))
}

/// When the body of a reply has a field that is called like a stream in a snapshot, such
/// as `media`, the daemon puts the published state of that stream beside it. The field
/// itself is what the method gave and has no [`crate::Publication`], so it cannot be
/// compared with events; this can.
pub fn read_snapshot(reply: &str) -> Result<Option<Snapshot>, WireError> {
    #[derive(Deserialize)]
    struct Body {
        snapshot: Option<Snapshot>,
    }
    read_body::<Body>(API, reply).map(|body| body.snapshot)
}

/// Puts the published states beside a reply whose body has a field called like them. The
/// keys stay sorted.
/// `project` is [`crate::publication::project`] of the state of a stream.
pub fn attach_snapshot(reply: &mut Value, project: impl Fn(&'static Stream) -> Value) {
    let body = &reply["data"];
    if reply["ok"] != true {
        return;
    }
    let states = stream::all().filter(|stream| body.get(stream.snapshot_key).is_some());
    let states = by_key(states.map(|stream| (stream, project(stream))));
    if !states.is_empty() {
        reply["data"]["snapshot"] = states.into();
        reply.sort_all_objects();
    }
}
