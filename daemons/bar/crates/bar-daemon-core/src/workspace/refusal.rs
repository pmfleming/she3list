//! What a method says no with.
use bar_api::compositor::workspaces::NotDone;
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
    workspace_wire::{MAX_WORKSPACE_ID, valid_request_id},
};
use shelllist_daemon_tokio::frames::say;
use shelllist_hyprland::IpcError;

use crate::activity::refusal::{Cause, Words, check};

impl Words for NotDone {}

pub(super) fn no(why: NotDone, sentence: impl Into<String>) -> anyhow::Error {
    say(why, sentence.into())
}

/// Like `ensure!`, for what the method has a word for.
macro_rules! need {
    ($right:expr, $why:ident, $($sentence:tt)+) => {
        if !$right {
            return Err($crate::workspace::refusal::no(
                bar_api::compositor::workspaces::NotDone::$why,
                format!($($sentence)+),
            ));
        }
    };
}
pub(super) use need;

/// The compositor did not say how it is, and nothing was asked of it yet.
pub(super) fn not_seen(error: anyhow::Error) -> anyhow::Error {
    no(NotDone::NoCompositor, format!("{error:#}"))
}

/// The compositor was asked to do something, and `rejected` is what it means when it says no.
pub(super) fn not_ordered(error: anyhow::Error, rejected: NotDone) -> anyhow::Error {
    let why = match error.downcast_ref::<IpcError>() {
        Some(IpcError::OutcomeUnknown | IpcError::InvalidReply) => return unconfirmed(error),
        Some(IpcError::Rejected(_)) => rejected,
        Some(IpcError::NotDelivered | IpcError::SessionGone { .. }) => NotDone::NoCompositor,
        // The files of the daemon itself.
        None => return error,
    };
    no(why, format!("{error:#}"))
}

/// The same for what looks itself whether everything is still as the caller believes.
pub(super) fn not_guarded(error: anyhow::Error) -> anyhow::Error {
    not_ordered(error, NotDone::Changed)
}

pub(super) fn unconfirmed(error: anyhow::Error) -> anyhow::Error {
    let sentence = format!("{error:#}");
    Cause::Unconfirmed.after(error, sentence)
}

pub(super) fn number_is_right(id: i64, field: FieldName) -> anyhow::Result<()> {
    let (least, most) = (1, MAX_WORKSPACE_ID);
    let rule = Rule::Range { least, most };
    let right = (least..=most).contains(&id);
    check(right, field, rule, "invalid workspace ID")
}

pub(super) fn request_is_right(id: &str) -> anyhow::Result<()> {
    let right = valid_request_id(id);
    check(
        right,
        field_name!("request_id"),
        Rule::Form,
        "invalid request key",
    )
}
