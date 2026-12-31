//! Kani harnesses. Compiled only by `cargo kani`.
//!
//! Every `cover!` must be satisfied, or the check fails: an unreachable cover
//! means the harness assumed the interesting inputs away.

use super::*;

fn any_header() -> Header {
    let kind = match kani::any::<u8>() % 3 {
        0 => Kind::Request,
        1 => Kind::Reply,
        _ => Kind::Event,
    };
    Header { kind, body_len: kani::any() }
}

/// Encoding then decoding gives the header back.
#[tv_contract::verifies("frame.round_trip")]
#[kani::proof]
fn round_trip() {
    let header = any_header();
    let encoded = encode(header);
    kani::cover!(encoded.is_some(), "some header is accepted");
    kani::cover!(encoded.is_none(), "some header is refused");
    match encoded {
        Some(bytes) => assert_eq!(decode(&bytes), Some(header)),
        None => assert!(header.body_len > MAX_BODY),
    }
}

/// Decoding any buffer of 0 to 6 bytes never panics, and what it accepts
/// is exactly what `encode` writes.
#[tv_contract::verifies("frame.decode.canonical", category = conformance)]
#[kani::proof]
fn decode_is_total_and_canonical() {
    let buf: [u8; 6] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= buf.len());
    let decoded = decode(&buf[..len]);
    kani::cover!(decoded.is_some(), "some buffer is accepted");
    kani::cover!(decoded.is_none() && len == 6, "some full buffer is refused");
    kani::cover!(len < 4, "short buffers are tried");
    if let Some(header) = decoded {
        assert_eq!(encode(header), Some([buf[0], buf[1], buf[2], buf[3]]));
    }
}
