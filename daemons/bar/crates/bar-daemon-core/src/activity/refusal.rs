//! What several methods say no with, each in its own words.
//!
//! The stores and the checks of a parameter do not know which method asks. They say one of these,
//! and [`refused`] finds the word of the method for it.
use std::fmt;

use bar_api::{
    activity::{
        agenda::{NotATime, NotChanged, NotRead},
        location::{NotLocated, NotSaved, NotSearched},
    },
    notifications::{NotTaken, active::NotHandled, history, settings::NotSet},
    status::{audio, brightness, media, search},
};
use bar_location_api::{MOST_LABEL, Place, Validate as _, WrongPlace};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Never, NotDone, Refused, Rule, Unknown},
};
use shelllist_daemon_tokio::frames::refusal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cause {
    /// This parameter is not as it has to be.
    Wrong(FieldName, Rule),
    /// The store is not open.
    Unavailable,
    /// Nobody knows the time zone of the computer.
    NoTimezone,
    /// Others were first. Nothing was done, and later it can be.
    Busy,
    /// It was begun, and nobody knows whether it was done.
    Unconfirmed,
}

/// A [`Cause`] with its sentence, which is for the journal and for the states that have one.
struct Said {
    cause: Cause,
    sentence: String,
}

impl fmt::Debug for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.sentence)
    }
}

impl fmt::Display for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.sentence)
    }
}

impl std::error::Error for Said {}

impl Cause {
    pub(crate) fn because(self, sentence: impl Into<String>) -> anyhow::Error {
        self.said(sentence).into()
    }

    /// The same, when it is known what failed.
    pub(crate) fn after(
        self,
        error: impl Into<anyhow::Error>,
        sentence: impl Into<String>,
    ) -> anyhow::Error {
        error.into().context(self.said(sentence))
    }

    fn said(self, sentence: impl Into<String>) -> Said {
        Said {
            cause: self,
            sentence: sentence.into(),
        }
    }
}

pub(crate) fn wrong(field: FieldName, rule: Rule, sentence: impl Into<String>) -> anyhow::Error {
    Cause::Wrong(field, rule).because(sentence)
}

/// Refuses a parameter unless it is `right`.
pub(crate) fn check(
    right: bool,
    field: FieldName,
    rule: Rule,
    sentence: &'static str,
) -> anyhow::Result<()> {
    if right {
        Ok(())
    } else {
        Err(wrong(field, rule, sentence))
    }
}

/// Refuses a place that nobody can be at.
pub(crate) fn place_is_right(place: &Place) -> anyhow::Result<()> {
    let Err(what) = place.validate() else {
        return Ok(());
    };
    let most = MOST_LABEL as u32;
    let degrees = |most| Rule::Range { least: -most, most };
    let label = Rule::Length { least: 0, most };
    let (field, rule) = match what {
        WrongPlace::Nameless => (field_name!("place.name"), Rule::Empty),
        WrongPlace::Name => (field_name!("place.name"), label),
        WrongPlace::Country => (field_name!("place.country"), label),
        WrongPlace::Region => (field_name!("place.region"), label),
        WrongPlace::Latitude => (field_name!("place.latitude"), degrees(90)),
        WrongPlace::Longitude => (field_name!("place.longitude"), degrees(180)),
        WrongPlace::Timezone => (field_name!("place.timezone"), Rule::Form),
    };
    Err(wrong(field, rule, what.to_string()))
}

/// An error of what the daemon itself has kept. That it is wrong is nothing that the caller
/// of a method did, so it loses its [`Cause`].
pub(crate) fn kept(error: anyhow::Error) -> anyhow::Error {
    if error.is::<Said>() {
        anyhow::anyhow!("{error:#}")
    } else {
        error
    }
}

/// The words of a method for what several of them say. `None` is a failure of the daemon.
pub(crate) trait Words: Sized + Send + Sync + 'static {
    const UNAVAILABLE: Option<Self> = None;
    const NO_TIMEZONE: Option<Self> = None;
}

impl Words for NotRead {
    const UNAVAILABLE: Option<Self> = Some(Self::Unavailable);
    const NO_TIMEZONE: Option<Self> = Some(Self::NoTimezone);
}
impl Words for NotChanged {
    const UNAVAILABLE: Option<Self> = Some(Self::Unavailable);
    const NO_TIMEZONE: Option<Self> = Some(Self::NoTimezone);
}
impl Words for NotSaved {
    const UNAVAILABLE: Option<Self> = Some(Self::Unavailable);
}
impl Words for NotATime {}
impl Words for NotSearched {}
impl Words for NotLocated {}
impl Words for NotTaken {
    const UNAVAILABLE: Option<Self> = Some(Self::Unavailable);
}
impl Words for NotHandled {}
impl Words for NotSet {}
impl Words for history::NotRead {}
impl Words for history::NotDeleted {}
impl Words for media::NotOperated {}
impl Words for media::NotChosen {}
impl Words for audio::NotAdjusted {}
impl Words for brightness::NotSet {}
impl Words for search::NotKept {}
impl Words for search::NotRanked {}
impl Words for Never {}

/// What a method answers for `error`.
pub(crate) fn refused<E: Words>(error: anyhow::Error) -> Refused<E> {
    let said = match error.downcast_ref::<Said>().map(|said| &said.cause) {
        Some(Cause::Wrong(field, rule)) => Some(Refused::Invalid {
            field: field.clone(),
            rule: rule.clone(),
        }),
        Some(Cause::Unavailable) => E::UNAVAILABLE.map(Refused::Said),
        Some(Cause::NoTimezone) => E::NO_TIMEZONE.map(Refused::Said),
        Some(Cause::Busy) => Some(Refused::NotDone(NotDone::Busy)),
        Some(Cause::Unconfirmed) => Some(Refused::Unknown(Unknown::Unconfirmed)),
        None => None,
    };
    match said {
        Some(said) => {
            tracing::debug!(why = format!("{error:#}"), "refused");
            said
        }
        None => refusal(error),
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;
    use shelllist_daemon_tokio::frames::say;

    use super::*;

    #[test]
    fn a_cause_gets_the_word_of_the_method_and_what_was_kept_wrongly_is_a_failure() {
        let not_open = || Cause::Unavailable.because("the store is not open");
        assert_eq!(not_open().to_string(), "the store is not open");
        let on_the_way = Err::<(), _>(not_open())
            .context("while reading")
            .unwrap_err();
        assert_eq!(refused(on_the_way), Refused::Said(NotRead::Unavailable));
        assert_eq!(refused(not_open()), Refused::Said(NotChanged::Unavailable));
        assert_eq!(refused(not_open()), Refused::Said(NotSaved::Unavailable));

        let title = || wrong(field_name!("title"), Rule::Empty, "title required");
        let (field, rule) = (field_name!("title"), Rule::Empty);
        assert_eq!(
            refused::<NotChanged>(title()),
            Refused::Invalid { field, rule }
        );
        let of_the_file = kept(title());
        assert_eq!(of_the_file.to_string(), "title required");
        for error in [of_the_file, not_open()] {
            assert!(matches!(refused::<NotATime>(error), Refused::Failed { .. }));
        }

        // What only one method says goes through.
        let full = say(NotChanged::Full, "agenda item capacity reached");
        assert_eq!(refused(full), Refused::Said(NotChanged::Full));
    }
}
