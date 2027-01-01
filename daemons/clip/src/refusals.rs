//! Which word of the api belongs to what went wrong here.
//!
//! Storage and the other parts fail with a [`BackendError`]: a kind, and a sentence for the
//! journal. A method answers with a [`Refused`], which has no sentence. What a kind means
//! depends on the method, so every refusal of the api says here which kinds it has a word for.
//! What nobody has a word for fails with a ticket, which is in the journal too.
use clip_api::refusals::{
    NoEntry, NoHistory, NoPage, NoScreenshot, NoThumbnail, NotActed, NotDeleted, NotEditable,
    NotPublished, NotSaved, NotSwitched, NotUpdated, NotWiped,
};
use shelllist_daemon_core::socket::{FieldName, Never, NotDone, Refused, Rule, Unknown};
use shelllist_daemon_tokio::frames::new_ticket;

use crate::backend::{BackendError, BackendErrorKind as Kind};

/// What a method says to a failure of this kind, if it has a word for it.
pub(crate) trait Words: Sized {
    fn of(kind: Kind) -> Option<Self>;
}

impl<E: Words> From<BackendError> for Refused<E> {
    fn from(error: BackendError) -> Self {
        if error.is_uncertain() {
            tracing::error!(%error, "nobody knows whether it was done");
            return Self::Unknown(Unknown::Unconfirmed);
        }
        let refused = match error.kind {
            Kind::Busy => Self::NotDone(NotDone::Busy),
            Kind::Stopping => Self::NotDone(NotDone::Stopping),
            kind => match E::of(kind) {
                Some(why) => Self::Said(why),
                None => {
                    let ticket = new_ticket();
                    tracing::error!(ticket, %error, "a method failed");
                    return Self::Failed { ticket };
                }
            },
        };
        tracing::debug!(%error, "refused");
        refused
    }
}

/// A parameter that breaks a rule, before anything is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    pub field: FieldName,
    pub rule: Rule,
}

impl<E> From<Invalid> for Refused<E> {
    fn from(Invalid { field, rule }: Invalid) -> Self {
        Self::Invalid { field, rule }
    }
}

impl Words for Never {
    fn of(_: Kind) -> Option<Self> {
        None
    }
}

impl Words for NoHistory {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::Damaged => Some(Self::Damaged),
            Kind::Unavailable => Some(Self::Unavailable),
            _ => None,
        }
    }
}

impl Words for NoPage {
    fn of(kind: Kind) -> Option<Self> {
        NoHistory::of(kind).map(Self::History)
    }
}

impl Words for NoEntry {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::NotFound => Some(Self::Gone),
            Kind::Stale => Some(Self::Changed),
            _ => NoHistory::of(kind).map(Self::History),
        }
    }
}

impl Words for NoThumbnail {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::InvalidData => Some(Self::NoPicture),
            _ => NoEntry::of(kind).map(Self::Entry),
        }
    }
}

impl Words for NotActed {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::InvalidData => Some(Self::NotForThis),
            Kind::TooLarge { most } => Some(Self::TooLarge { most }),
            Kind::FileGone => Some(Self::FileGone),
            Kind::CopyLeft => Some(Self::CopyLeft),
            _ => NoEntry::of(kind).map(Self::Entry),
        }
    }
}

impl Words for NotDeleted {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::CopyLeft => Some(Self::CopyLeft),
            _ => NoEntry::of(kind).map(Self::Entry),
        }
    }
}

impl Words for NotEditable {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::InvalidData => Some(Self::NotForThis),
            _ => NoEntry::of(kind).map(Self::Entry),
        }
    }
}

impl Words for NotSaved {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::TooLarge { most } => Some(Self::TooLarge { most }),
            _ => NoEntry::of(kind).map(Self::Entry),
        }
    }
}

impl Words for NotPublished {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::TooLarge { most } => Some(Self::TooLarge { most }),
            _ => None,
        }
    }
}

impl Words for NoScreenshot {
    fn of(kind: Kind) -> Option<Self> {
        (kind == Kind::OneRuns).then_some(Self::OneRuns)
    }
}

impl Words for NotSwitched {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::NotStored => Some(Self::NotStored),
            Kind::NotFollowed => Some(Self::NotFollowed),
            _ => NoHistory::of(kind).map(Self::History),
        }
    }
}

impl Words for NotUpdated {
    fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::NotFollowed => Some(Self::NotFollowed),
            _ => NoHistory::of(kind).map(Self::History),
        }
    }
}

impl Words for NotWiped {
    fn of(kind: Kind) -> Option<Self> {
        NoHistory::of(kind).map(Self::History)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused<E: Words>(kind: Kind) -> Refused<E> {
        BackendError::new(kind, "made up").into()
    }

    #[test]
    fn what_was_not_done_is_told_from_what_nobody_knows() {
        let lost = BackendError::uncertain("made up");
        // Whatever it is called later, nobody knows whether it was done.
        let lost = [lost.clone(), lost.of_kind(Kind::NotFollowed)];
        for lost in lost {
            let refused = Refused::<NotSwitched>::from(lost);
            assert_eq!(refused, Refused::Unknown(Unknown::Unconfirmed));
            assert!(!refused.nothing_happened());
        }
        let busy = refused::<NoPage>(Kind::Busy);
        assert_eq!(busy, Refused::NotDone(NotDone::Busy));
        let stopping = refused::<Never>(Kind::Stopping);
        assert_eq!(stopping, Refused::NotDone(NotDone::Stopping));
    }

    #[test]
    fn a_kind_has_the_word_that_the_method_has_for_it() {
        let history = NoEntry::History(NoHistory::Damaged);
        let damaged = Refused::Said(NotActed::Entry(history));
        assert_eq!(refused(Kind::Damaged), damaged);
        let gone = Refused::Said(NotSaved::Entry(NoEntry::Gone));
        assert_eq!(refused(Kind::NotFound), gone);
        let large = Refused::Said(NotPublished::TooLarge { most: 7 });
        assert_eq!(refused(Kind::TooLarge { most: 7 }), large);
        // No file of an entry is a matter of a page, so that is a fault.
        assert!(matches!(
            refused::<NoPage>(Kind::FileGone),
            Refused::Failed { .. }
        ));
        assert!(matches!(
            refused::<Never>(Kind::Unavailable),
            Refused::Failed { .. }
        ));
    }
}
