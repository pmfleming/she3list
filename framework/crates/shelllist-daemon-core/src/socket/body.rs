//! The body of a frame: one value of a serde type, as bytes.
//!
//! This file alone names the encoder. To change it, change this file, and the line in
//! `Cargo.toml` that the fingerprint reads.
use std::{cell::Cell, fmt};

use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

/// Room that is made for a body before its bytes are there.
const FIRST_ROOM: usize = 64 * 1024;

/// One encoded value. At most `u32::MAX` bytes.
///
/// It may hold a secret, so `{:?}` prints only the size, and the bytes are wiped when
/// it is dropped and whenever it moves to a larger place.
#[derive(Default)]
pub struct Body(Zeroizing<Vec<u8>>);

impl fmt::Debug for Body {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "<{} bytes>", self.0.len())
    }
}

/// Why a value has no bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotWrite {
    /// It needs more than the limit. No more than the limit was kept in memory.
    TooLarge,
    /// The type does not go into this format. See [the attributes](super#attributes).
    Type,
}

impl fmt::Display for CannotWrite {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "the value is larger than the limit",
            Self::Type => "a value of this type cannot be written",
        })
    }
}

impl std::error::Error for CannotWrite {}

/// Why bytes are no value of the type. It never says what was in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotRead {
    /// The bytes end before the value does.
    TooShort,
    /// There are bytes after the value.
    TooLong,
    /// Bytes that are no value of the type.
    Content,
    /// The type does not come out of this format. See [the attributes](super#attributes).
    Type,
}

impl fmt::Display for CannotRead {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooShort => "the body ends too early",
            Self::TooLong => "the body goes on after the value",
            Self::Content => "the body is no value of the type",
            Self::Type => "a value of this type cannot be read",
        })
    }
}

impl std::error::Error for CannotRead {}

impl Body {
    /// Writes a value, and stops as soon as it needs more than `most` bytes.
    pub fn write<T: Serialize + ?Sized>(value: &T, most: u32) -> Result<Self, CannotWrite> {
        let _within = Within::enter();
        postcard::serialize_with_flavor(
            value,
            Bounded {
                body: Self::default(),
                most: most as usize,
            },
        )
        .map_err(|error| match error {
            postcard::Error::SerializeBufferFull => CannotWrite::TooLarge,
            _ => CannotWrite::Type,
        })
    }

    /// Reads the value. All bytes must belong to it.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T, CannotRead> {
        let _within = Within::enter();
        match postcard::take_from_bytes(&self.0) {
            Ok((value, [])) => Ok(value),
            Ok(_) => Err(CannotRead::TooLong),
            Err(postcard::Error::DeserializeUnexpectedEnd) => Err(CannotRead::TooShort),
            Err(postcard::Error::WontImplement | postcard::Error::NotYetImplemented) => {
                Err(CannotRead::Type)
            }
            Err(_) => Err(CannotRead::Content),
        }
    }

    /// Whether this is the body of an [`Answer`](super::Answer) with a result, for whoever
    /// does not know its types. A refusal is none, and neither is what cannot be read.
    #[must_use]
    pub fn is_result(&self) -> bool {
        // Which of the two it is comes first, whatever is in them.
        let first = postcard::take_from_bytes::<Result<(), ()>>(&self.0);
        matches!(first, Ok((Ok(()), _)))
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn length(&self) -> u32 {
        // Nothing makes a longer one: both limits are 32 bits wide.
        u32::try_from(self.0.len()).unwrap_or(u32::MAX)
    }

    /// An empty body that will have `length` bytes. A length is only a claim: room for
    /// all of it is made when the bytes have come.
    pub(super) fn for_length(length: u32) -> Self {
        let room = FIRST_ROOM.min(length as usize);
        Self(Zeroizing::new(Vec::with_capacity(room)))
    }

    /// Adds bytes, up to `most` in all. `Vec` would leave a copy behind when it grows.
    pub(super) fn extend(&mut self, bytes: &[u8], most: usize) {
        let needed = self.0.len() + bytes.len();
        if needed > self.0.capacity() {
            let room = (2 * self.0.capacity()).min(most).max(needed);
            let mut wider = Zeroizing::new(Vec::with_capacity(room));
            wider.extend_from_slice(&self.0);
            self.0 = wider;
        }
        self.0.extend_from_slice(bytes);
    }
}

struct Bounded {
    body: Body,
    most: usize,
}

impl postcard::ser_flavors::Flavor for Bounded {
    type Output = Body;

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        if bytes.len() > self.most - self.body.0.len() {
            return Err(postcard::Error::SerializeBufferFull);
        }
        self.body.extend(bytes, self.most);
        Ok(())
    }

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(&[byte])
    }

    fn finalize(self) -> postcard::Result<Body> {
        Ok(self.body)
    }
}

thread_local! {
    static WITHIN: Cell<bool> = const { Cell::new(false) };
}

/// Lasts while this codec writes or reads on this thread, also through a panic.
struct Within {
    before: bool,
}

impl Within {
    fn enter() -> Self {
        Self {
            before: WITHIN.replace(true),
        }
    }
}

impl Drop for Within {
    fn drop(&mut self) {
        WITHIN.set(self.before);
    }
}

/// Whether this codec is at work, and not some other format. What must not get into
/// other formats asks this.
pub(super) fn within_codec() -> bool {
    WITHIN.get()
}

/// Lets `work` handle values as this codec does, a [`Secret`](super::Secret) too. For the
/// tests that make up values.
pub(crate) fn as_codec<R>(work: impl FnOnce() -> R) -> R {
    let _within = Within::enter();
    work()
}

/// The texts in a value, and here and there a few bytes that happen to be one.
pub(crate) fn texts<T: Serialize + ?Sized>(value: &T) -> Vec<String> {
    /// The encoder hands over the bytes of a text in one piece.
    struct Texts(Vec<String>);
    impl postcard::ser_flavors::Flavor for Texts {
        type Output = Vec<String>;

        fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
            self.0.extend(String::from_utf8(bytes.to_vec()));
            Ok(())
        }

        fn try_push(&mut self, _: u8) -> postcard::Result<()> {
            Ok(())
        }

        fn finalize(self) -> postcard::Result<Vec<String>> {
            Ok(self.0)
        }
    }
    let _within = Within::enter();
    postcard::serialize_with_flavor(value, Texts(Vec::new())).unwrap_or_default()
}
