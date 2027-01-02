//! What a method for the displays says no with.
use std::collections::HashSet;

use bar_api::compositor::displays::{NotChanged, Problem, layout::Setting};
use shelllist_daemon_core::{field_name, socket::Rule};
use shelllist_daemon_tokio::frames::say;
use shelllist_hyprland::IpcError;

use super::{
    layout::{connector, mode},
    rules::*,
};
use crate::activity::refusal::{Cause, Words, check};

impl Words for NotChanged {}

pub(crate) fn no(why: NotChanged, sentence: impl Into<String>) -> anyhow::Error {
    say(why, sentence.into())
}

pub(super) fn impossible(problem: Problem, sentence: impl Into<String>) -> anyhow::Error {
    no(NotChanged::Impossible(problem), sentence)
}

/// Like `ensure!`, for what the methods have a word for.
macro_rules! need {
    ($right:expr, $why:expr, $($sentence:tt)+) => {
        if !$right {
            return Err($crate::display_policy::refusal::no($why, format!($($sentence)+)));
        }
    };
}
pub(super) use need;

/// The compositor did not say how it is, and nothing was asked of it yet.
pub(super) fn not_seen(error: anyhow::Error) -> anyhow::Error {
    let sentence = format!("{error:#}");
    no(NotChanged::NoCompositor, sentence)
}

/// The compositor was asked to change something.
pub(super) fn not_ordered(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<IpcError>() {
        Some(IpcError::OutcomeUnknown | IpcError::InvalidReply) => unconfirmed(error),
        Some(_) => not_seen(error),
        None => error,
    }
}

pub(super) fn unconfirmed(error: anyhow::Error) -> anyhow::Error {
    let sentence = format!("{error:#}");
    Cause::Unconfirmed.after(error, sentence)
}

/// Refuses numbers and texts that no display can have. What is possible with the displays that
/// are here is [`LayoutRules::validate`].
pub(super) fn settings_are_right(outputs: &[Setting]) -> anyhow::Result<()> {
    let range = |least, most| Rule::Range { least, most };
    let (least, most) = (1, MOST_OUTPUTS as u32);
    check(
        (1..=MOST_OUTPUTS).contains(&outputs.len()),
        field_name!("outputs"),
        Rule::Length { least, most },
        "Choose between one and sixteen outputs",
    )?;
    let names: HashSet<_> = outputs.iter().map(|it| &it.name).collect();
    check(
        names.len() == outputs.len(),
        field_name!("outputs.name"),
        Rule::Repeated,
        "Duplicate display connector",
    )?;
    for it in outputs {
        let place = |value: i32| value.unsigned_abs() <= MOST_POSITION;
        let advanced = it.advanced.wire().validate();
        let fields = [
            (connector(&it.name), field_name!("outputs.name"), Rule::Form),
            (
                mode(&it.mode).is_some(),
                field_name!("outputs.mode"),
                Rule::Form,
            ),
            (
                place(it.x),
                field_name!("outputs.x"),
                range(-i64::from(MOST_POSITION), MOST_POSITION.into()),
            ),
            (
                place(it.y),
                field_name!("outputs.y"),
                range(-i64::from(MOST_POSITION), MOST_POSITION.into()),
            ),
            // From a half to four.
            (
                SCALES.contains(&it.scale),
                field_name!("outputs.scale"),
                Rule::Form,
            ),
            (
                it.transform <= 7,
                field_name!("outputs.transform"),
                range(0, 7),
            ),
            (
                it.mirror_of.is_empty() || connector(&it.mirror_of),
                field_name!("outputs.mirror_of"),
                Rule::Form,
            ),
            (
                it.relative.as_ref().is_none_or(|it| it.gap <= MOST_GAP),
                field_name!("outputs.relative.gap"),
                range(0, MOST_GAP.into()),
            ),
            (
                advanced.is_ok(),
                field_name!("outputs.advanced"),
                Rule::Form,
            ),
        ];
        for (right, field, rule) in fields {
            check(right, field, rule, "Invalid display setting")?;
        }
    }
    Ok(())
}

pub(super) const MOST_OUTPUTS: usize = 16;
pub(super) const MOST_POSITION: u32 = 32_768;
pub(super) const MOST_GAP: u16 = 4_096;
pub(super) const SCALES: std::ops::RangeInclusive<f64> = 0.5..=4.0;

#[cfg(test)]
mod tests {
    use shelllist_daemon_core::socket::{NotDone, Refused, Unknown};

    use super::*;
    use crate::activity::refusal::refused;

    #[test]
    fn what_the_compositor_did_decides_whether_something_was_done() {
        for (error, answer) in [
            (
                IpcError::NotDelivered,
                Refused::Said(NotChanged::NoCompositor),
            ),
            (
                IpcError::Rejected("no".into()),
                Refused::Said(NotChanged::NoCompositor),
            ),
            (
                IpcError::OutcomeUnknown,
                Refused::Unknown(Unknown::Unconfirmed),
            ),
            (
                IpcError::InvalidReply,
                Refused::Unknown(Unknown::Unconfirmed),
            ),
        ] {
            assert_eq!(refused::<NotChanged>(not_ordered(error.into())), answer);
        }
        let ours = refused::<NotChanged>(not_ordered(anyhow::anyhow!("disk full")));
        assert!(matches!(ours, Refused::Failed { .. }));
        assert_ne!(ours, Refused::NotDone(NotDone::Busy));
    }
}
