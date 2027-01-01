//! The header of a frame: 15 bytes, in this order, with the high byte first.
//!
//! | Bytes | What |
//! |---|---|
//! | 4 | the length of the body alone |
//! | 1 | the kind: 1 to 3 from a caller, 4 to 6 from a daemon |
//! | 2 | the method of a `Call`, the stream of a `Watch`, otherwise zero |
//! | 8 | the number |
use std::fmt;

/// The size of a header, always.
pub const HEADER_BYTES: usize = 15;

/// What a caller sends.
///
/// The caller picks the number and uses it once on a connection. Everything that
/// comes back for it carries the same one. With 64 bits, counting up never ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FromCaller {
    /// Do something. The body has the parameters.
    Call { number: u64, method: u16 },
    /// Tell me of this from now on. The body says which part.
    Watch { number: u64, stream: u16 },
    /// No more of this number. There is no body.
    Stop { number: u64 },
}

/// What a daemon sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FromDaemon {
    /// The body is an [`Answer`](super::Answer).
    Answer { number: u64 },
    /// The body is an [`Event`](super::Event).
    Event { number: u64 },
    /// The body is an [`Ended`](super::Ended).
    Ended { number: u64 },
}

/// Why the bytes are no frames. It never says what they were.
///
/// There is no next frame after it. Where one begins is known only from the length
/// of the one before, and a header that is wrong in one place cannot be trusted in
/// that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadFrame {
    /// A kind that the other side does not send.
    Kind,
    /// A method or a stream on a frame that has none.
    Target,
    /// A body on a frame that has none.
    Body,
    /// The stream ended inside a frame.
    CutShort,
}

impl fmt::Display for BadFrame {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Kind => "a frame of no known kind",
            Self::Target => "a frame with a method where none belongs",
            Self::Body => "a frame with a body where none belongs",
            Self::CutShort => "the stream ended inside a frame",
        })
    }
}

impl std::error::Error for BadFrame {}

/// The parts of a header, before anybody asks whether they fit together.
struct Parts {
    length: u32,
    kind: u8,
    target: u16,
    number: u64,
}

impl Parts {
    const fn to_bytes(&self) -> [u8; HEADER_BYTES] {
        let [a, b, c, d] = self.length.to_be_bytes();
        let [e, f] = self.target.to_be_bytes();
        let [g, h, i, j, k, l, m, n] = self.number.to_be_bytes();
        [a, b, c, d, self.kind, e, f, g, h, i, j, k, l, m, n]
    }

    const fn from_bytes(bytes: &[u8; HEADER_BYTES]) -> Self {
        let [a, b, c, d, kind, e, f, g, h, i, j, k, l, m, n] = *bytes;
        Self {
            length: u32::from_be_bytes([a, b, c, d]),
            kind,
            target: u16::from_be_bytes([e, f]),
            number: u64::from_be_bytes([g, h, i, j, k, l, m, n]),
        }
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::FromCaller {}
    impl Sealed for super::FromDaemon {}
}

/// A header of one of the two directions.
pub trait Header: sealed::Sealed + fmt::Debug + Copy + Eq {
    /// The header in front of a body of this length. `None` for a `Stop` with a body,
    /// and for nothing else.
    fn encode(self, length: u32) -> Option<[u8; HEADER_BYTES]>;
    /// The header and the length of the body.
    fn decode(bytes: &[u8; HEADER_BYTES]) -> Result<(Self, u32), BadFrame>;
    fn number(self) -> u64;
}

impl Header for FromCaller {
    fn encode(self, length: u32) -> Option<[u8; HEADER_BYTES]> {
        let (kind, target, number) = match self {
            Self::Call { number, method } => (1, method, number),
            Self::Watch { number, stream } => (2, stream, number),
            Self::Stop { number } if length == 0 => (3, 0, number),
            Self::Stop { .. } => return None,
        };
        let parts = Parts {
            length,
            kind,
            target,
            number,
        };
        Some(parts.to_bytes())
    }

    fn decode(bytes: &[u8; HEADER_BYTES]) -> Result<(Self, u32), BadFrame> {
        let Parts {
            length,
            kind,
            target,
            number,
        } = Parts::from_bytes(bytes);
        let header = match kind {
            1 => Self::Call {
                number,
                method: target,
            },
            2 => Self::Watch {
                number,
                stream: target,
            },
            3 if target != 0 => return Err(BadFrame::Target),
            3 if length != 0 => return Err(BadFrame::Body),
            3 => Self::Stop { number },
            _ => return Err(BadFrame::Kind),
        };
        Ok((header, length))
    }

    fn number(self) -> u64 {
        match self {
            Self::Call { number, .. } | Self::Watch { number, .. } | Self::Stop { number } => {
                number
            }
        }
    }
}

impl Header for FromDaemon {
    fn encode(self, length: u32) -> Option<[u8; HEADER_BYTES]> {
        let (kind, number) = match self {
            Self::Answer { number } => (4, number),
            Self::Event { number } => (5, number),
            Self::Ended { number } => (6, number),
        };
        let parts = Parts {
            length,
            kind,
            target: 0,
            number,
        };
        Some(parts.to_bytes())
    }

    fn decode(bytes: &[u8; HEADER_BYTES]) -> Result<(Self, u32), BadFrame> {
        let Parts {
            length,
            kind,
            target,
            number,
        } = Parts::from_bytes(bytes);
        let header = match kind {
            4 => Self::Answer { number },
            5 => Self::Event { number },
            6 => Self::Ended { number },
            _ => return Err(BadFrame::Kind),
        };
        if target != 0 {
            return Err(BadFrame::Target);
        }
        Ok((header, length))
    }

    fn number(self) -> u64 {
        match self {
            Self::Answer { number } | Self::Event { number } | Self::Ended { number } => number,
        }
    }
}
