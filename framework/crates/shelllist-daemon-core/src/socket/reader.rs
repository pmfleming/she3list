//! Frames out of a stream of bytes, however it is cut.
use super::{BadFrame, Body, HEADER_BYTES, Header};

/// What came.
#[derive(Debug)]
pub enum Arrived<H> {
    Frame {
        header: H,
        body: Body,
    },
    /// The body is larger than the limit. It was not kept and will be skipped. This is
    /// said as soon as the header is there, and the stream goes on.
    TooLarge {
        header: H,
        length: u32,
        most: u32,
    },
    /// There is no limit for this header, so nobody expects it: a method that this
    /// daemon does not serve, or a number that nobody waits for any more. The body is
    /// skipped, and the stream goes on.
    Unexpected {
        header: H,
    },
}

enum At<H> {
    Header {
        bytes: [u8; HEADER_BYTES],
        filled: usize,
    },
    Body {
        header: H,
        length: usize,
        body: Body,
    },
    Skipping {
        left: usize,
    },
    Ended(BadFrame),
}

const START_BYTES: [u8; HEADER_BYTES] = [0; HEADER_BYTES];

/// Reads the frames of one direction: `FrameReader<FromCaller>` in a daemon,
/// `FrameReader<FromDaemon>` in a caller. One for each connection, after the opening.
pub struct FrameReader<H>(At<H>);

impl<H: Header> Default for FrameReader<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H: Header> FrameReader<H> {
    const START: At<H> = At::Header {
        bytes: START_BYTES,
        filled: 0,
    };

    #[must_use]
    pub const fn new() -> Self {
        Self(Self::START)
    }

    /// Takes bytes from the front of `bytes` up to the end of one frame. Call it again
    /// with the rest until it gives `None`: then all bytes are taken.
    ///
    /// `most` says how long the body behind a header may be, `None` if nobody expects
    /// that header. It is asked once for each frame, before any of the body is kept.
    ///
    /// After an error every further call gives the same error and takes nothing.
    pub fn feed(
        &mut self,
        bytes: &mut &[u8],
        mut most: impl FnMut(&H) -> Option<u32>,
    ) -> Result<Option<Arrived<H>>, BadFrame> {
        loop {
            match &mut self.0 {
                At::Ended(error) => return Err(*error),
                At::Header {
                    bytes: head,
                    filled,
                } => {
                    let part = take(bytes, HEADER_BYTES - *filled);
                    head[*filled..*filled + part.len()].copy_from_slice(part);
                    *filled += part.len();
                    if *filled < HEADER_BYTES {
                        return Ok(None);
                    }
                    let head = *head;
                    if let Some(arrived) = self.begin(&head, &mut most)? {
                        return Ok(Some(arrived));
                    }
                }
                At::Body {
                    header,
                    length,
                    body,
                } => {
                    let left = *length - body.bytes().len();
                    let part = take(bytes, left);
                    body.extend(part, *length);
                    if part.len() < left {
                        return Ok(None);
                    }
                    let arrived = Arrived::Frame {
                        header: *header,
                        body: std::mem::take(body),
                    };
                    self.0 = Self::START;
                    return Ok(Some(arrived));
                }
                At::Skipping { left } => {
                    *left -= take(bytes, *left).len();
                    if *left > 0 {
                        return Ok(None);
                    }
                    self.0 = Self::START;
                }
            }
        }
    }

    /// A header is there. Whatever needs no body can be told at once.
    fn begin(
        &mut self,
        head: &[u8; HEADER_BYTES],
        most: &mut impl FnMut(&H) -> Option<u32>,
    ) -> Result<Option<Arrived<H>>, BadFrame> {
        let (header, length) = H::decode(head).inspect_err(|error| self.0 = At::Ended(*error))?;
        let most = most(&header);
        if most.is_some_and(|most| length <= most) {
            self.0 = At::Body {
                header,
                length: length as usize,
                body: Body::for_length(length),
            };
            return Ok(None);
        }
        self.0 = At::Skipping {
            left: length as usize,
        };
        Ok(Some(match most {
            Some(most) => Arrived::TooLarge {
                header,
                length,
                most,
            },
            None => Arrived::Unexpected { header },
        }))
    }

    /// How long the body will be that has begun and is not whole yet. `None` between two frames
    /// and while a body is skipped.
    #[must_use]
    pub const fn unfinished(&self) -> Option<usize> {
        match &self.0 {
            At::Body { length, .. } => Some(*length),
            _ => None,
        }
    }

    /// How many bytes of a body are still to come, whether it is kept or skipped.
    #[must_use]
    pub fn left(&self) -> usize {
        match &self.0 {
            At::Body { length, body, .. } => *length - body.bytes().len(),
            At::Skipping { left } => *left,
            _ => 0,
        }
    }

    /// Drops what there is of that body, and skips the rest: for whoever finds that there is no
    /// room for it. Gives its header.
    pub fn skip_unfinished(&mut self) -> Option<H> {
        let At::Body {
            header,
            length,
            body,
        } = &self.0
        else {
            return None;
        };
        let (header, left) = (*header, *length - body.bytes().len());
        self.0 = At::Skipping { left };
        Some(header)
    }

    /// The stream has ended. It may do so only between two frames.
    pub const fn finish(&self) -> Result<(), BadFrame> {
        match &self.0 {
            At::Header { filled: 0, .. } | At::Skipping { left: 0 } => Ok(()),
            At::Ended(error) => Err(*error),
            _ => Err(BadFrame::CutShort),
        }
    }
}

fn take<'a>(bytes: &mut &'a [u8], most: usize) -> &'a [u8] {
    let (part, rest) = bytes.split_at(most.min(bytes.len()));
    *bytes = rest;
    part
}
