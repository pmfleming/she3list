//! Frames into a stream of bytes, however much of them it takes at a time.
use std::sync::Arc;

use super::{Body, FromCaller, FromDaemon, HEADER_BYTES, Header};

/// One frame on its way out.
///
/// The body is shared. The same encoded event goes to every watcher, each with a
/// header of its own.
///
/// Write what [`parts`](Self::parts) gives, tell [`advance`](Self::advance) how much was
/// taken, and repeat until [`is_done`](Self::is_done). A frame that was begun must be
/// finished before the next one, or the connection closed.
#[derive(Debug)]
pub struct Outgoing {
    head: [u8; HEADER_BYTES],
    body: Arc<Body>,
    written: usize,
}

impl Outgoing {
    #[must_use]
    pub fn call(number: u64, method: u16, parameters: impl Into<Arc<Body>>) -> Self {
        Self::new(FromCaller::Call { number, method }, parameters.into())
    }

    #[must_use]
    pub fn watch(number: u64, stream: u16, part: impl Into<Arc<Body>>) -> Self {
        Self::new(FromCaller::Watch { number, stream }, part.into())
    }

    #[must_use]
    pub fn stop(number: u64) -> Self {
        Self::new(FromCaller::Stop { number }, Arc::default())
    }

    #[must_use]
    pub fn answer(number: u64, answer: impl Into<Arc<Body>>) -> Self {
        Self::new(FromDaemon::Answer { number }, answer.into())
    }

    #[must_use]
    pub fn event(number: u64, event: impl Into<Arc<Body>>) -> Self {
        Self::new(FromDaemon::Event { number }, event.into())
    }

    #[must_use]
    pub fn ended(number: u64, why: impl Into<Arc<Body>>) -> Self {
        Self::new(FromDaemon::Ended { number }, why.into())
    }

    fn new(header: impl Header, body: Arc<Body>) -> Self {
        Self {
            head: header
                .encode(body.length())
                .expect("only a `Stop` has no body, and `stop` gives it none"),
            body,
            written: 0,
        }
    }

    /// What is still to be written: the rest of the header, and the rest of the body.
    /// Two parts, for a write that takes several at once.
    #[must_use]
    pub fn parts(&self) -> [&[u8]; 2] {
        let body = self.body.bytes();
        let of_body = self.written.saturating_sub(HEADER_BYTES).min(body.len());
        [
            &self.head[self.written.min(HEADER_BYTES)..],
            &body[of_body..],
        ]
    }

    /// The stream took this many bytes of the parts, counted over both.
    pub fn advance(&mut self, bytes: usize) {
        self.written = self.written.saturating_add(bytes);
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.written >= HEADER_BYTES + self.body.bytes().len()
    }
}
