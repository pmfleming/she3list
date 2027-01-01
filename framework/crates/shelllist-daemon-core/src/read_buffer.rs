//! Where the bytes of a socket lie between the read and the codec.
use zeroize::{Zeroize, Zeroizing};

const ROOM: usize = 32 * 1024;

/// Room for one read. What was read is wiped as soon as it was used, and the whole when it
/// is dropped: a frame can hold a secret, and the codec wipes only its own copy.
///
/// Every user of [`socket`](crate::socket) reads through one of these.
pub struct ReadBuffer(Zeroizing<Vec<u8>>);

impl Default for ReadBuffer {
    fn default() -> Self {
        Self(Zeroizing::new(vec![0; ROOM]))
    }
}

impl ReadBuffer {
    /// For the read. Never empty.
    pub fn space(&mut self) -> &mut [u8] {
        &mut self.0
    }

    /// Gives `work` the first `count` bytes, which a read has filled, and wipes them.
    ///
    /// # Panics
    /// When `count` is more than [`space`](Self::space) has.
    pub fn take<R>(&mut self, count: usize, work: impl FnOnce(&[u8]) -> R) -> R {
        let read = &mut self.0[..count];
        let result = work(read);
        read.zeroize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::ReadBuffer;

    #[test]
    fn nothing_of_a_read_is_left_after_it_was_used() {
        let mut buffer = ReadBuffer::default();
        buffer.space()[..7].copy_from_slice(b"hunter2");
        assert_eq!(buffer.take(7, <[u8]>::to_vec), b"hunter2");
        assert!(buffer.space().iter().all(|byte| *byte == 0));
        assert!(!buffer.space().is_empty());
    }
}
