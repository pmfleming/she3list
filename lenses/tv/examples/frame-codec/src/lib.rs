//! A four-byte frame header: magic byte, kind, and a big-endian body length.
//!
//! The Kani harnesses in `verification.rs` check it for every possible input.

#[cfg(kani)]
mod verification;

/// First byte of every frame.
pub const MAGIC: u8 = 0x53;

/// Largest body a header may announce.
pub const MAX_BODY: u16 = 4096;

/// What a frame carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Request,
    Reply,
    Event,
}

/// A decoded frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub body_len: u16,
}

/// Writes a header, or returns `None` when the body is too long.
pub fn encode(header: Header) -> Option<[u8; 4]> {
    if header.body_len > MAX_BODY {
        return None;
    }
    let kind = match header.kind {
        Kind::Request => 1,
        Kind::Reply => 2,
        Kind::Event => 3,
    };
    let [hi, lo] = header.body_len.to_be_bytes();
    Some([MAGIC, kind, hi, lo])
}

/// Reads a header from the front of `buf`; `None` means it is short or malformed.
///
/// # Contract FRAME-1
///
/// Promise: for every header that `encode` accepts, `decode` returns it unchanged.
///
/// # Contract FRAME-2
///
/// Promise: for every buffer of up to 6 bytes, `decode` never panics, and it
/// accepts exactly the buffers whose first four bytes `encode` can produce.
pub fn decode(buf: &[u8]) -> Option<Header> {
    if buf.len() < 4 || buf[0] != MAGIC {
        return None;
    }
    let kind = match buf[1] {
        1 => Kind::Request,
        2 => Kind::Reply,
        3 => Kind::Event,
        _ => return None,
    };
    let body_len = u16::from_be_bytes([buf[2], buf[3]]);
    if body_len > MAX_BODY {
        return None;
    }
    Some(Header { kind, body_len })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples() {
        let h = Header { kind: Kind::Reply, body_len: 258 };
        assert_eq!(encode(h), Some([MAGIC, 2, 1, 2]));
        assert_eq!(decode(&[MAGIC, 2, 1, 2, 99]), Some(h));
        assert_eq!(decode(&[MAGIC, 2, 1]), None);
        assert_eq!(encode(Header { kind: Kind::Event, body_len: MAX_BODY + 1 }), None);
    }
}
