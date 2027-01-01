//! The opening block: 72 bytes that each side sends before anything else.
//!
//! Its form never changes, so two different builds can still tell that they differ.
use std::{fmt, str};

/// The size of the block, always.
pub const OPENING_BYTES: usize = MARK.len() + NAME_BYTES + FINGERPRINT_BYTES;
/// The first bytes of everything that speaks this socket.
pub const MARK: [u8; 8] = *b"she3list";
/// The longest name of an api.
pub const NAME_BYTES: usize = 32;
/// The size of a fingerprint.
pub const FINGERPRINT_BYTES: usize = 32;

const NAME_AT: usize = MARK.len();
const FINGERPRINT_AT: usize = NAME_AT + NAME_BYTES;

/// The name of an api, such as `bar-api`: 1 to 32 small letters, digits and hyphens.
/// Zeros fill the rest of its 32 bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ApiName([u8; NAME_BYTES]);

impl ApiName {
    /// Made for constants: a name that is none stops the build.
    ///
    /// # Panics
    /// When `name` is no name of an api.
    #[must_use]
    pub const fn new(name: &str) -> Self {
        let name = name.as_bytes();
        assert!(name.len() <= NAME_BYTES, "the name of an api is too long");
        let mut padded = [0; NAME_BYTES];
        let mut at = 0;
        while at < name.len() {
            // A zero would end the name there.
            assert!(name[at] != 0, "the name of an api has no zero byte");
            padded[at] = name[at];
            at += 1;
        }
        assert!(
            is_name(&padded),
            "the name of an api has small letters, digits and hyphens"
        );
        Self(padded)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        let length = self.0.iter().position(|byte| *byte == 0);
        str::from_utf8(&self.0[..length.unwrap_or(NAME_BYTES)]).unwrap_or_default()
    }
}

/// At least one letter, and after the first zero nothing but zeros.
const fn is_name(padded: &[u8; NAME_BYTES]) -> bool {
    let mut at = 0;
    while at < NAME_BYTES {
        match padded[at] {
            b'a'..=b'z' | b'0'..=b'9' | b'-' => {
                if at > 0 && padded[at - 1] == 0 {
                    return false;
                }
            }
            0 if at > 0 => {}
            _ => return false,
        }
        at += 1;
    }
    true
}

impl fmt::Debug for ApiName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What the sources of an api come to. Two builds whose types could differ have
/// different ones. See [`fingerprint`](super::fingerprint) for how it is made.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; FINGERPRINT_BYTES]);

impl Fingerprint {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; FINGERPRINT_BYTES]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn to_bytes(self) -> [u8; FINGERPRINT_BYTES] {
        self.0
    }

    /// Reads the 64 digits that `Display` writes. Made for a constant out of
    /// `env!`: a text of another kind stops the build.
    ///
    /// # Panics
    /// When `text` is not 64 digits of 0-9 and a-f.
    #[must_use]
    pub const fn from_hex(text: &str) -> Self {
        const fn digit(byte: u8) -> u8 {
            match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                _ => panic!("a fingerprint has the digits 0-9 and a-f"),
            }
        }
        let text = text.as_bytes();
        assert!(
            text.len() == 2 * FINGERPRINT_BYTES,
            "a fingerprint has 64 digits"
        );
        let mut bytes = [0; FINGERPRINT_BYTES];
        let mut at = 0;
        while at < FINGERPRINT_BYTES {
            bytes[at] = digit(text[2 * at]) * 16 + digit(text[2 * at + 1]);
            at += 1;
        }
        Self(bytes)
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// Who speaks: an api, as one build has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opening {
    pub name: ApiName,
    pub fingerprint: Fingerprint,
}

/// Why two sides do not go on. It never says what the other side sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    /// The mark is another one: this is no socket of ours, or one from before.
    NotOurs,
    /// Ours, and another api. It is also what a name is that no api can have.
    OtherApi,
    /// The same api from other sources. It ends when both come from one build.
    OtherBuild,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotOurs => "not a socket of she3list",
            Self::OtherApi => "another api",
            Self::OtherBuild => "another build",
        })
    }
}

impl std::error::Error for Mismatch {}

impl Opening {
    /// Made for a constant, see [`on_socket!`](crate::on_socket): the name of the crate, and
    /// the digits that [`build_script`](super::build_script) gives.
    ///
    /// # Panics
    /// When one of them is none.
    #[must_use]
    pub const fn of(name: &str, fingerprint: &str) -> Self {
        Self {
            name: ApiName::new(name),
            fingerprint: Fingerprint::from_hex(fingerprint),
        }
    }

    #[must_use]
    pub fn encode(&self) -> [u8; OPENING_BYTES] {
        let mut block = [0; OPENING_BYTES];
        block[..NAME_AT].copy_from_slice(&MARK);
        block[NAME_AT..FINGERPRINT_AT].copy_from_slice(&self.name.0);
        block[FINGERPRINT_AT..].copy_from_slice(&self.fingerprint.0);
        block
    }

    /// Who sent this block. For a program that speaks to several daemons, such as
    /// one that shows the traffic. Everybody else asks [`check`](Self::check).
    pub fn decode(block: &[u8; OPENING_BYTES]) -> Result<Self, Mismatch> {
        let (mark, rest) = block.split_at(NAME_AT);
        let (padded, sum) = rest.split_at(NAME_BYTES);
        if mark != MARK {
            return Err(Mismatch::NotOurs);
        }
        let mut name = [0; NAME_BYTES];
        name.copy_from_slice(padded);
        if !is_name(&name) {
            return Err(Mismatch::OtherApi);
        }
        let mut fingerprint = [0; FINGERPRINT_BYTES];
        fingerprint.copy_from_slice(sum);
        Ok(Self {
            name: ApiName(name),
            fingerprint: Fingerprint(fingerprint),
        })
    }

    /// Whether the other side, which sent this block, is the same build as this one.
    pub fn check(&self, theirs: &[u8; OPENING_BYTES]) -> Result<(), Mismatch> {
        let theirs = Self::decode(theirs)?;
        if theirs.name != self.name {
            Err(Mismatch::OtherApi)
        } else if theirs.fingerprint != self.fingerprint {
            Err(Mismatch::OtherBuild)
        } else {
            Ok(())
        }
    }
}
