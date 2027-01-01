//! The socket as a listener and a caller use it, from outside the crate.
mod attributes;
mod bodies;
mod fingerprints;
mod frames;
mod opening;
mod refusals;
mod secrets;

use shelllist_daemon_core::socket::{Arrived, Body, FrameReader, FromDaemon, Header};

/// A body with just these bytes, as the other side could have sent them.
fn body(bytes: &[u8]) -> Body {
    let length = u32::try_from(bytes.len()).unwrap();
    let head = FromDaemon::Answer { number: 1 }.encode(length).unwrap();
    let frame = [&head, bytes].concat();
    let arrived = FrameReader::<FromDaemon>::new().feed(&mut frame.as_slice(), |_| Some(u32::MAX));
    match arrived {
        Ok(Some(Arrived::Frame { body, .. })) => body,
        other => panic!("one frame, not {other:?}"),
    }
}
