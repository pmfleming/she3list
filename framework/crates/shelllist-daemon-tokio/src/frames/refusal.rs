//! A refusal on its way through code that speaks `anyhow`.
//!
//! What a method refuses is a type without sentences, and it is found out deep in a daemon,
//! between files and other programs that fail with sentences. So it travels as the cause of
//! an `anyhow::Error`, and [`refusal`] finds it again where the answer is written. Everything
//! else that fails there is [`Refused::Failed`]: the journal has the sentence, and the caller
//! gets the number of its line.
use std::{
    borrow::Cow,
    error::Error,
    fmt::{self, Debug},
};

use shelllist_daemon_core::socket::Refused;

use super::new_ticket;

struct Carried<E> {
    refused: Refused<E>,
    sentence: Cow<'static, str>,
}

impl<E> Debug for Carried<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.sentence)
    }
}

impl<E> fmt::Display for Carried<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.sentence)
    }
}

impl<E> Error for Carried<E> {}

/// An error that [`refusal`] gives back as `refused`. The sentence is for the journal, and
/// for whoever shows the error without asking what it is. Nothing secret belongs in it.
pub fn refuse<E: Send + Sync + 'static>(
    refused: Refused<E>,
    sentence: impl Into<Cow<'static, str>>,
) -> anyhow::Error {
    let sentence = sentence.into();
    Carried { refused, sentence }.into()
}

/// The same for what the method itself says.
pub fn say<E: Send + Sync + 'static>(
    why: E,
    sentence: impl Into<Cow<'static, str>>,
) -> anyhow::Error {
    refuse(Refused::Said(why), sentence)
}

/// What to answer. `E` has to be the type that was given to [`refuse`]: a refusal of another
/// method is not one here, and ends in the journal.
#[must_use]
pub fn refusal<E: Send + Sync + 'static>(error: anyhow::Error) -> Refused<E> {
    match error.downcast::<Carried<E>>() {
        Ok(carried) => {
            tracing::debug!(why = %carried.sentence, "refused");
            carried.refused
        }
        Err(error) => {
            let ticket = new_ticket();
            tracing::error!(ticket, error = format!("{error:#}"), "a method failed");
            Refused::Failed { ticket }
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;
    use shelllist_daemon_core::socket::NotDone;

    use super::*;

    #[test]
    fn a_refusal_comes_through_and_everything_else_gets_a_ticket() {
        #[derive(Debug, PartialEq)]
        struct Mine(u8);
        #[derive(Debug, PartialEq)]
        struct Other;

        let error = say(Mine(3), "three of them");
        assert_eq!(error.to_string(), "three of them");
        // What is said about it on the way does not hide it.
        let error = Err::<(), _>(error).context("while counting").unwrap_err();
        assert_eq!(refusal(error), Refused::Said(Mine(3)));
        let busy = refuse::<Mine>(Refused::NotDone(NotDone::Busy), "busy");
        assert_eq!(refusal(busy), Refused::<Mine>::NotDone(NotDone::Busy));

        let foreign = refusal::<Mine>(say(Other, "of another method"));
        let broken = refusal::<Mine>(anyhow::anyhow!("the disk is full"));
        let (Refused::Failed { ticket: first }, Refused::Failed { ticket: second }) =
            (foreign, broken)
        else {
            panic!("no ticket");
        };
        assert!(first < second);
    }
}
