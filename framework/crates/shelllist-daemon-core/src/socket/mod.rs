//! The socket between a daemon and its callers: what the bytes are, and nothing else.
//!
//! Nothing here reads or writes a socket, waits, or knows a runtime. The listener of the
//! daemons (tokio), the client of the shell (async-io) and a blocking caller all use this.
//! Nothing uses it yet.
//!
//! **The opening.** Each side sends its [`Opening`] at once: 72 bytes whose form never
//! changes. Then it reads the block of the other side and asks [`Opening::check`].
mod opening;

pub use opening::{
    ApiName, FINGERPRINT_BYTES, Fingerprint, MARK, Mismatch, NAME_BYTES, OPENING_BYTES, Opening,
};
