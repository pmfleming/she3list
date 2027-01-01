//! Why a daemon did not do what it was asked, as a type.
//!
//! There are no sentences here. The shell writes the words.
use std::{borrow::Cow, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::body::within_codec;

/// The body of an `Answer`.
pub type Answer<R, E> = Result<R, Refused<E>>;

/// Why there is no result.
///
/// The question that matters is whether something may have happened. `NotDone` and
/// `Invalid` say no. `Unknown` says perhaps, and then nobody repeats the call: read the
/// state instead. See [`nothing_happened`](Self::nothing_happened).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refused<E> {
    /// The method's own refusal.
    Said(E),
    /// A parameter breaks a rule. Nothing happened.
    Invalid { field: FieldName, rule: Rule },
    /// The request was turned away before anything was done.
    NotDone(NotDone),
    /// It may have happened.
    Unknown(Unknown),
    /// The daemon tried and it failed, in a way that the method has no word for. The
    /// journal has the rest beside this ticket.
    Failed { ticket: u64 },
}

impl<E> Refused<E> {
    /// Whether the daemon certainly did nothing. What `Said` and `Failed` leave behind
    /// only the method can tell, so they do not count.
    #[must_use]
    pub const fn nothing_happened(&self) -> bool {
        matches!(self, Self::Invalid { .. } | Self::NotDone(_))
    }
}

/// Turned away before the method was called. In lines of JSON this is the outcome
/// `rejected-before-dispatch` and the code `request-too-large`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotDone {
    /// Too much at once: for the connection, the daemon, the method or the caller, or
    /// too much earlier work that never came to an end.
    Busy,
    /// The parameters are larger than the method takes.
    TooLarge { most: u32 },
    /// The daemon is going away and begins nothing new.
    Stopping,
    /// Another daemon of the same api has this method or stream.
    NotServed,
    /// The body is no value of the method's type. Between equal builds that is a fault
    /// in one of them.
    Unreadable,
}

/// The method was called, and its result is lost. In lines of JSON this is
/// `outcome-unknown`.
///
/// A connection that closes before the answer means the same. Nobody is left to send
/// that, so the caller finds it out by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unknown {
    /// It took longer than the daemon waits. It may still be going on.
    Late,
    /// The result is larger than the method may give.
    TooLarge,
    /// The result could not be written.
    Unwritable,
    /// The daemon did it, and what it was done to has not said whether it took: a database,
    /// another program.
    Unconfirmed,
    /// The method broke off in the middle. The journal has the rest beside this ticket.
    Broke { ticket: u64 },
}

/// What is wrong with a parameter. Numbers in it are limits, never what was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    /// It must be given.
    Missing,
    /// It must not be empty.
    Empty,
    /// It has too few or too many characters, bytes or entries.
    Length { least: u32, most: u32 },
    /// The number lies outside these two, which are allowed themselves.
    Range { least: i64, most: i64 },
    /// It is not written as such a thing is: an address, a path, a date.
    Form,
    /// The same entry is in it twice.
    Repeated,
    /// It does not go together with this other parameter.
    Against { other: FieldName },
}

/// The longest name of a field.
const MOST_BYTES: usize = 64;

/// The name of a parameter. It is made only by [`field_name!`](crate::field_name) out of a
/// literal, so that nothing a caller sent can get into a refusal as a name.
///
/// ```
/// let name = shelllist_daemon_core::field_name!("start_percent");
/// assert_eq!(name.as_str(), "start_percent");
/// ```
///
/// A text that is made while the program runs is refused by the compiler:
///
/// ```compile_fail
/// let sent = String::from("hunter2");
/// let name = shelllist_daemon_core::field_name!(sent);
/// ```
///
/// ```compile_fail,E0597
/// let sent = String::from("hunter2");
/// let name = shelllist_daemon_core::socket::FieldName::from_literal(&sent);
/// ```
///
/// ```compile_fail,E0277
/// let sent = String::from("hunter2");
/// let name: shelllist_daemon_core::socket::FieldName = sent.into();
/// ```
///
/// So is a literal that is no name: small letters, digits, `_` and `.`, at most 64.
///
/// ```compile_fail,E0080
/// let name = shelllist_daemon_core::field_name!("Not a name");
/// ```
///
/// The caller has to read one from the socket. That works only in this codec, and only
/// for what could be a name.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct FieldName(Cow<'static, str>);

impl FieldName {
    /// For [`field_name!`](crate::field_name), not for direct use.
    #[doc(hidden)]
    #[must_use]
    pub const fn from_literal(name: &'static str) -> Self {
        assert!(
            is_name(name),
            "a field has small letters, digits, `_` and `.`"
        );
        Self(Cow::Borrowed(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

const fn is_name(name: &str) -> bool {
    let name = name.as_bytes();
    let mut at = 0;
    while at < name.len() {
        if !matches!(name[at], b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.') {
            return false;
        }
        at += 1;
    }
    !name.is_empty() && name.len() <= MOST_BYTES
}

/// The [`FieldName`](crate::socket::FieldName) of a literal, checked while building.
#[macro_export]
macro_rules! field_name {
    ($name:literal) => {
        const { $crate::socket::FieldName::from_literal($name) }
    };
}

impl fmt::Debug for FieldName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for FieldName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if !within_codec() {
            return Err(de::Error::custom(
                "the name of a field comes only from the socket",
            ));
        }
        let name = String::deserialize(deserializer)?;
        if is_name(&name) {
            Ok(Self(Cow::Owned(name)))
        } else {
            Err(de::Error::custom("not the name of a field"))
        }
    }
}
