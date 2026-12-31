//! SHA-256 over the documents that `tv-policy` defines.

use sha2::{Digest as _, Sha256};
use tv_policy::{CodeHash, ContentHash, Digest, StatementHash, ToolchainHash};

pub fn digest(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

pub fn content_hash(bytes: &[u8]) -> ContentHash {
    ContentHash(digest(bytes))
}

/// Hash of a [`tv_policy::documents::statement`] document.
pub fn statement_hash(document: &str) -> StatementHash {
    StatementHash(digest(document.as_bytes()))
}

/// Hash of a [`tv_policy::documents::code`] document.
pub fn code_hash(document: &str) -> CodeHash {
    CodeHash(digest(document.as_bytes()))
}

/// Hash of a [`tv_policy::documents::toolchain`] document.
pub fn toolchain_hash(document: &str) -> ToolchainHash {
    ToolchainHash(digest(document.as_bytes()))
}

/// One digest for a list of fields. Lengths are hashed too, so that moving a
/// character from one field to the next gives another digest.
pub fn fields_digest(fields: &[&str]) -> Digest {
    let mut hasher = Sha256::new();
    for field in fields {
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field.as_bytes());
    }
    Digest(hasher.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_abc() {
        assert_eq!(
            digest(b"abc").to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn field_boundaries_count() {
        assert_ne!(fields_digest(&["ab", "c"]), fields_digest(&["a", "bc"]));
        assert_ne!(fields_digest(&["a"]), fields_digest(&["a", ""]));
    }
}
