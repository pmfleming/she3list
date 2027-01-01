//! The socket between a daemon and its callers: what the bytes are, and nothing else.
//!
//! Nothing here reads or writes a socket, waits, or knows a runtime. The listener of the
//! daemons (tokio), the client of the shell (async-io) and a blocking caller all use this.
//! [`declare_api!`](crate::declare_api) makes the apis for it, see [`api`](crate::api). No
//! daemon speaks it yet.
//!
//! # What is decided
//!
//! **The opening.** Each side sends its [`Opening`] at once: 72 bytes whose form never
//! changes. Then it reads the block of the other side and asks [`Opening::check`]. Both
//! sides see the same two blocks, so both come to the same answer, and no further byte has
//! to say it. On a [`Mismatch`] the connection is closed, and nothing was read with the
//! wrong types. Nobody negotiates, and nobody counts a version: the [`Fingerprint`] is made
//! from the sources by [`build_script`].
//!
//! **The frame.** A header of 15 bytes and a body, see [`Header`]. All numbers in a header
//! have the high byte first. The header is outside the body, so one encoded event goes to
//! all watchers.
//!
//! **The number.** The caller picks it, and every one is higher than all before it on the
//! connection. Answer, events and end carry it. A daemon that sees one that is not higher
//! closes the connection: so none is used twice, and nobody keeps a list.
//!
//! **The order of frames for one number**, which ends with one last frame and nothing after it:
//!
//! - a call gets one `Answer`, or `Ended::Stopped` when the caller said `Stop` before it;
//! - a watch gets `Event`s, the whole state first, and one `Ended`;
//! - a call whose work goes on after its answer gets a result, and then what a watch gets. After
//!   a refusal it gets nothing more.
//!
//! A `Stop` can cross with the last frame, and means nothing then.
//!
//! **Limits.** The reader asks for the limit of each header before it keeps any of the body:
//! a function from a header to the most bytes, or to `None` if nobody expects it. In a
//! daemon that is a `match` on the method or the stream. In a caller it is a look at the
//! table of open numbers. A body over the limit is skipped as it comes, never kept, and the
//! stream goes on, so that the daemon can answer [`NotDone::TooLarge`]. Room for a body is
//! made as its bytes come, not when a header claims them.
//!
//! **After a bad frame** there is no next one. [`BadFrame`] ends the reader for good, and the
//! connection must be closed. Lines could be found again at the next line feed, frames
//! cannot.
//!
//! **The body** is written by [`Body::write`] and read by [`Body::read`]. Nothing outside
//! `body.rs` names the encoder. A body that is no value of its type does not end the stream,
//! because the frame around it was whole. No error of this module has a byte of its input.
//!
//! **Refusals** are types, see [`Refused`]. What was "rejected before dispatch" is
//! [`NotDone`], and what was "outcome unknown" is [`Unknown`].
//!
//! **Secrets** are in a [`Secret`].
//!
//! # Attributes
//!
//! The encoder writes fields in their order, without names. Both sides must therefore agree
//! on every field, and the reader cannot look ahead to see what comes. These attributes of
//! serde break that and do not belong on a type that crosses the socket:
//!
//! | Attribute | What happens |
//! |---|---|
//! | `skip_serializing_if` | The worst one. A field that is left out moves all later ones forward. The reader may notice, or may take one field for another without an error. |
//! | `flatten` | It cannot be written: a map of unknown length. |
//! | `untagged` | It is written, and cannot be read: nothing says which variant it is. |
//! | `tag`, with or without `content` | It is written, and cannot be read. Plain enums have a number in front and need no tag. |
//! | `skip_serializing` or `skip_deserializing` alone | As bad as the first: one side has the field and the other has not. `skip` is both, and harmless. |
//!
//! A list of values that take no bytes, such as `Vec<()>`, does not belong there either: a
//! few bytes can claim any number of them, and the reader counts them all.
//!
//! Nor does a type that contains itself, such as a tree. The reader goes as deep as the bytes
//! say, and three thousand of them are enough to end an unoptimised program.
//!
//! `serde_json::Value` is the same case as `untagged`. Attributes about names (`rename`,
//! `alias`, `deny_unknown_fields`) do nothing, and neither does `default`: a field is always
//! there. `tests/socket/attributes.rs` shows each of them, and
//! `src/rules.rs` and the tests that `declare_api!` writes keep them out of an api.
//!
//! # Who decides the rest
//!
//! Deadlines, how many of each there may be, who may connect, and what happens to a slow
//! reader are no matter of the bytes. Each of the three who use them says it in its own
//! documentation: the listener in `frames` of `shelllist-daemon-tokio`, the caller for command
//! lines in [`blocking_caller`](crate::blocking_caller), and the one of the shell in
//! `ui/client`.
mod body;
mod event;
mod fingerprint;
mod frame;
mod opening;
mod reader;
mod refused;
mod secret;
mod writer;

pub use body::{Body, CannotRead, CannotWrite};
pub(crate) use body::{as_codec, texts};
pub use event::{Ended, Event, Never};
pub use fingerprint::{build_script, fingerprint};
pub use frame::{BadFrame, FromCaller, FromDaemon, HEADER_BYTES, Header};
pub use opening::{
    ApiName, FINGERPRINT_BYTES, Fingerprint, MARK, Mismatch, NAME_BYTES, OPENING_BYTES, Opening,
};
pub use reader::{Arrived, FrameReader};
pub use refused::{Answer, FieldName, NotDone, Refused, Rule, Unknown};
pub use secret::Secret;
pub use writer::Outgoing;
