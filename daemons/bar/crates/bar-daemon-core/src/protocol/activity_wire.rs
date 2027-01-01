//! What the activity methods answer. Refresh acceptance is not provider completion.
use bar_api::{
    activity::{ActivityState, RefreshOperation, RefreshState, Refreshed},
    replies::ErrorCode,
};

use super::Refusal;

pub(crate) fn refreshed(activity: ActivityState) -> Refreshed {
    let state = RefreshState::Accepted;
    Refreshed {
        activity,
        operation: RefreshOperation { state },
    }
}

/// The refusal of a method that failed.
pub(crate) fn failed(code: ErrorCode) -> impl Fn(anyhow::Error) -> Refusal {
    move |error| Refusal::new(code, error.to_string())
}
