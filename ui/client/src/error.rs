//! What can become of a request, and why a daemon is away.

use std::fmt;

use serde_json::error::Category;
use shelllist_daemon_core::socket::{CannotRead, Mismatch, Refused};
use shelllist_daemon_core::{ApiError, TransportRefusal, WireError};

/// Codes by which the framework around every daemon says what became of a request.
const REJECTED: &str = "rejected-before-dispatch";
const TOO_LARGE: &str = "request-too-large";
const UNKNOWN: &str = "outcome-unknown";

/// Why there is no daemon to talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Nobody listens at the socket.
    NotRunning,
    /// The socket is there and cannot be used.
    Unreachable(String),
    /// It ended the connection.
    Closed,
    /// The connection is of no more use: an error, or a line that is not a message.
    Broken(String),
    /// It took the connection or a subscription and never answered.
    Silent,
    /// It speaks another protocol or version. Versions are not negotiated: this stays
    /// until another daemon is started.
    OtherApi {
        /// What it speaks.
        protocol: String,
        /// In which version.
        version: u32,
    },
    /// It is another daemon, or another build of this one, and nothing was asked of it. That is
    /// a fault of the installation, where both are replaced together. It is not tried again
    /// until it is gone or another daemon listens there.
    Mismatch(Mismatch),
}

impl fmt::Display for Why {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => formatter.write_str("it is not running"),
            Self::Unreachable(error) => write!(formatter, "it cannot be reached: {error}"),
            Self::Closed => formatter.write_str("it closed the connection"),
            Self::Broken(error) => write!(formatter, "the connection broke: {error}"),
            Self::Silent => formatter.write_str("it does not answer"),
            Self::OtherApi { protocol, version } => {
                write!(formatter, "it speaks {protocol} {version}")
            }
            Self::Mismatch(Mismatch::OtherBuild) => {
                formatter.write_str("the shell and this service are from different builds")
            }
            Self::Mismatch(Mismatch::OtherApi) => formatter.write_str("another daemon is there"),
            Self::Mismatch(Mismatch::NotOurs) => {
                formatter.write_str("something else listens there")
            }
        }
    }
}

/// The daemon certainly did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotSent {
    /// There is no daemon.
    Away(Why),
    /// The deadline passed while the request waited for its turn.
    TimedOut,
    /// Too many requests wait already.
    Busy,
    /// The request is larger than a daemon takes.
    TooLarge,
    /// The parameters cannot be written.
    Unwritable,
    /// It was sent, and the daemon turned it away before it did anything.
    Rejected(String),
    /// The client's work has ended, see [`crate::Client::new`].
    Stopped,
}

/// The daemon had the request and may have carried it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unknown {
    /// The deadline passed. The daemon goes on with it, and its answer is ignored.
    TimedOut,
    /// The connection went before the answer came.
    Lost(Why),
    /// The daemon says itself that it does not know.
    Reported(String),
    /// The client's work has ended.
    Stopped,
}

/// Why there is no answer, for whoever does not know the type of it.
#[derive(Debug)]
pub(crate) enum Failed {
    NotSent(NotSent),
    Unknown(Unknown),
}

/// Why a request has no result.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The daemon certainly did nothing. It is safe to ask again.
    NotSent(NotSent),
    /// Nobody knows whether it was done. Read the state before anything is repeated.
    Unknown(Unknown),
    /// The daemon refused, and says why. Its `api` crate knows the codes.
    Refused(Box<ApiError>),
    /// The daemon answered, and the answer is not what the type says.
    Unreadable(String),
}

impl Error {
    /// Whether the daemon was away, before or after it had the request.
    #[must_use]
    pub const fn away(&self) -> Option<&Why> {
        match self {
            Self::NotSent(NotSent::Away(why)) | Self::Unknown(Unknown::Lost(why)) => Some(why),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(why) => {
                formatter.write_str("not done: ")?;
                match why {
                    NotSent::Away(why) => why.fmt(formatter),
                    NotSent::TimedOut => formatter.write_str("the time was up before its turn"),
                    NotSent::Busy => formatter.write_str("too many requests wait"),
                    NotSent::TooLarge => formatter.write_str("the request is too large"),
                    NotSent::Unwritable => formatter.write_str("the request cannot be written"),
                    NotSent::Rejected(error) => formatter.write_str(error),
                    NotSent::Stopped => formatter.write_str("the client has stopped"),
                }
            }
            Self::Unknown(why) => {
                formatter.write_str("perhaps done: ")?;
                match why {
                    Unknown::TimedOut => formatter.write_str("no answer in time"),
                    Unknown::Lost(why) => why.fmt(formatter),
                    Unknown::Reported(error) => formatter.write_str(error),
                    Unknown::Stopped => formatter.write_str("the client has stopped"),
                }
            }
            Self::Refused(error) => write!(formatter, "{}: {}", error.code, error.message),
            Self::Unreadable(error) => write!(formatter, "the answer cannot be read: {error}"),
        }
    }
}

impl std::error::Error for Error {}

/// Why a request to a daemon that speaks frames has no result. `E` is what only its method
/// refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskError<E> {
    /// The daemon certainly did nothing. It is safe to ask again.
    NotSent(NotSent),
    /// Nobody knows whether it was done. Read the state before anything is repeated.
    Unknown(Unknown),
    /// The daemon says why.
    Refused(Refused<E>),
    /// The daemon answered, and the answer is not what the type says. Between equal builds
    /// that is a fault in one of them.
    Unreadable(CannotRead),
}

impl<E> AskError<E> {
    /// Whether the daemon certainly did nothing.
    #[must_use]
    pub const fn nothing_happened(&self) -> bool {
        match self {
            Self::NotSent(_) => true,
            Self::Refused(refused) => refused.nothing_happened(),
            Self::Unknown(_) | Self::Unreadable(_) => false,
        }
    }

    /// Whether the daemon was away, before or after it had the request.
    #[must_use]
    pub const fn away(&self) -> Option<&Why> {
        match self {
            Self::NotSent(NotSent::Away(why)) | Self::Unknown(Unknown::Lost(why)) => Some(why),
            _ => None,
        }
    }
}

impl<E: fmt::Debug> fmt::Display for AskError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(why) => Error::NotSent(why.clone()).fmt(formatter),
            Self::Unknown(why) => Error::Unknown(why.clone()).fmt(formatter),
            Self::Refused(refused) => write!(formatter, "refused: {refused:?}"),
            Self::Unreadable(error) => write!(formatter, "the answer cannot be read: {error}"),
        }
    }
}

impl<E: fmt::Debug> std::error::Error for AskError<E> {}

impl From<Unknown> for Error {
    fn from(why: Unknown) -> Self {
        Self::Unknown(why)
    }
}

impl<E> From<Unknown> for AskError<E> {
    fn from(why: Unknown) -> Self {
        Self::Unknown(why)
    }
}

impl<E> From<Failed> for AskError<E> {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::NotSent(why) => Self::NotSent(why),
            Failed::Unknown(why) => Self::Unknown(why),
        }
    }
}

impl From<WireError> for Error {
    fn from(error: WireError) -> Self {
        match error {
            WireError::Refused(error) => match error.code.as_str() {
                REJECTED | TOO_LARGE => Self::NotSent(NotSent::Rejected(error.message)),
                UNKNOWN => Self::Unknown(Unknown::Reported(error.message)),
                _ => Self::Refused(error),
            },
            WireError::OtherApi { protocol, version } => {
                Self::Unknown(Unknown::Lost(Why::OtherApi { protocol, version }))
            }
            error => Self::Unreadable(describe(&error)),
        }
    }
}

impl From<TransportRefusal> for Error {
    fn from(refusal: TransportRefusal) -> Self {
        if refusal.outcome.as_deref() == Some(REJECTED) {
            Self::NotSent(NotSent::Rejected(refusal.error))
        } else {
            Self::Unknown(Unknown::Reported(refusal.error))
        }
    }
}

/// What is wrong with a message, without what is in it: that may be a secret, and
/// this goes into the log.
pub(crate) fn describe(error: &WireError) -> String {
    let WireError::Json(error) = error else {
        return error.to_string();
    };
    let text = error.to_string();
    if text.starts_with("missing field") {
        return text;
    }
    let what = match error.classify() {
        Category::Data => "a value of another kind",
        Category::Syntax | Category::Eof | Category::Io => "not JSON",
    };
    format!("{what} at column {}", error.column())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_a_message_does_not_get_into_the_log() {
        let error = |text| WireError::from(serde_json::from_str::<u32>(text).unwrap_err());
        assert_eq!(
            describe(&error(r#""hunter2""#)),
            "a value of another kind at column 9"
        );
        assert_eq!(describe(&error("hunter2")), "not JSON at column 1");
    }

    #[test]
    fn the_words_of_the_framework_say_what_became_of_a_request() {
        let refused = |code| Error::from(WireError::Refused(Box::new(ApiError::new(code, "text"))));
        assert!(matches!(refused(REJECTED), Error::NotSent(_)));
        assert!(matches!(refused(TOO_LARGE), Error::NotSent(_)));
        assert!(matches!(refused(UNKNOWN), Error::Unknown(_)));
        assert!(matches!(refused("stale-state"), Error::Refused(it) if it.code == "stale-state"));
        let refused = |outcome: Option<&str>| {
            Error::from(TransportRefusal {
                error: "text".into(),
                outcome: outcome.map(Into::into),
            })
        };
        assert!(matches!(refused(Some(REJECTED)), Error::NotSent(_)));
        assert!(matches!(refused(Some(UNKNOWN)), Error::Unknown(_)));
        assert!(matches!(refused(None), Error::Unknown(_)));
    }
}
