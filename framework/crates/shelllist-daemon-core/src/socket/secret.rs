//! A value that must not be seen: a passphrase, a code, the content of the clipboard.
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};
use zeroize::Zeroize;

use super::body::within_codec;

/// Keeps text or bytes out of everything but the socket.
///
/// - `{:?}` prints only the size. There is no `Display`.
/// - Reading it takes [`reveal_secret`](Self::reveal_secret). Search the sources for that
///   name to find every place that does.
/// - It is wiped when it is dropped.
/// - Another format than this codec, such as JSON, neither writes nor reads it. So a
///   type can have a `Secret` only once its daemon speaks this socket.
///
/// It has no `Clone`, because every copy is one more to look after: share it in an `Arc`.
/// It has no `==`, so a test compares what two values are written as.
///
/// What it cannot do: wipe what was copied before the value came into it, or after
/// `reveal_secret`. A large `Vec<u8>` is such a case: serde lets it grow while reading.
/// Use `String` for text.
///
/// ```compile_fail,E0277
/// # use shelllist_daemon_core::socket::Secret;
/// println!("{}", Secret::new(String::from("made up")));
/// ```
///
/// ```compile_fail,E0599
/// # use shelllist_daemon_core::socket::Secret;
/// let _ = Secret::new(String::from("made up")).clone();
/// ```
pub struct Secret<T: Zeroize + AsRef<[u8]>>(T);

impl<T: Zeroize + AsRef<[u8]>> Secret<T> {
    #[must_use]
    pub const fn new(content: T) -> Self {
        Self(content)
    }

    /// The content. Use it where it stands, and do not keep it.
    #[must_use]
    pub const fn reveal_secret(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize + AsRef<[u8]>> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize + AsRef<[u8]>> fmt::Debug for Secret<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "<{} bytes>", self.0.as_ref().len())
    }
}

impl<T: Zeroize + AsRef<[u8]> + Serialize> Serialize for Secret<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if within_codec() {
            self.0.serialize(serializer)
        } else {
            Err(ser::Error::custom("a secret goes only into the socket"))
        }
    }
}

impl<'de, T: Zeroize + AsRef<[u8]> + Deserialize<'de>> Deserialize<'de> for Secret<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if within_codec() {
            T::deserialize(deserializer).map(Self)
        } else {
            Err(de::Error::custom("a secret comes only out of the socket"))
        }
    }
}
