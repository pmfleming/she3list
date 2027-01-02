//! Why the methods about notifications are refused.
use super::Refusal;
/// The refusal of a method that failed.
pub(crate) fn failed(
    code: bar_api::replies::ErrorCode,
) -> impl Fn(anyhow::Error) -> super::Refusal {
    move |error| super::Refusal::new(code, error.to_string())
}
use crate::activity::notifications::history::HistoryError;
use bar_api::{notifications::history::HistoryRequest, replies::ErrorCode};

pub(crate) fn native_required() -> Refusal {
    Refusal::new(
        ErrorCode::NativeNotificationsRequired,
        "native notifications are disabled",
    )
}
pub(crate) fn not_found(id: u32) -> Refusal {
    Refusal::new(
        ErrorCode::NotificationNotFound,
        format!("notification {id} is not active"),
    )
}
pub(crate) fn not_snoozed() -> Refusal {
    Refusal::new(
        ErrorCode::NotificationSnoozeFailed,
        "notification is unavailable or duration has elapsed",
    )
}
pub(crate) fn no_action() -> Refusal {
    Refusal::new(
        ErrorCode::NotificationActionNotFound,
        "notification or action is unavailable",
    )
}
pub(crate) fn positive_id(id: u32) -> Result<u32, Refusal> {
    (id > 0).then_some(id).ok_or_else(|| {
        Refusal::new(
            ErrorCode::ValidationError,
            "notification id must be positive",
        )
    })
}
pub(crate) fn bounded_limit(request: &HistoryRequest) -> Result<usize, Refusal> {
    if request.before_history_id.is_some_and(|id| id <= 0) {
        return Err(Refusal::new(
            ErrorCode::ValidationError,
            "before_history_id must be positive or null",
        ));
    }
    Ok(request.limit.min(200))
}
pub(crate) fn unread(error: HistoryError) -> Refusal {
    Refusal::new(error.code(), error.message())
}
