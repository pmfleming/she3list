//! An entry worked out before it is stored, so that the storage thread only writes.
use super::{
    MAX_ENTRY_BYTES,
    contents::{INLINE_BYTES, Pending},
    database::path_text,
};
use crate::{
    classification::{INSPECTION_LIMIT, bounded_preview},
    history::content::{LocalImageSource, ResolvedContent},
    model::kind_label,
};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, collections::HashSet};

pub(super) struct Prepared {
    pub mime: String,
    pub resolved_mime: String,
    pub kind: &'static str,
    pub preview: String,
    pub digest: Vec<u8>,
    pub size: usize,
    /// Whether the whole content is text; only then is it searched.
    pub searchable: bool,
    /// Local paths that the text names, one to a line.
    pub paths: HashSet<String>,
    pub local_image: Option<LocalImageSource>,
}

/// Where the bytes of a new entry are.
pub(super) enum Body {
    Row(Vec<u8>),
    File(Pending),
}

impl Prepared {
    pub fn new(mime: &str, bytes: &[u8]) -> Self {
        let resolved = ResolvedContent::resolve(mime, bytes, MAX_ENTRY_BYTES);
        let text = std::str::from_utf8(bytes).ok();
        Self {
            mime: mime.to_owned(),
            resolved_mime: resolved.mime().to_owned(),
            kind: kind_label(resolved.kind()),
            preview: bounded_preview(bytes, INSPECTION_LIMIT),
            digest: Sha256::digest(bytes).to_vec(),
            size: bytes.len(),
            searchable: text.is_some(),
            paths: text
                .into_iter()
                .flat_map(str::lines)
                .filter_map(local_path)
                .collect(),
            local_image: resolved.into_local_image(),
        }
    }

    pub fn is_large(&self) -> bool {
        self.size > INLINE_BYTES
    }
}

/// A `file:` URI line names a local path that the entry references.
fn local_path(line: &str) -> Option<String> {
    let line = line.trim();
    if !line.get(..5)?.eq_ignore_ascii_case("file:") {
        return None;
    }
    let path = url::Url::parse(line).ok()?.to_file_path().ok()?;
    path_text(&path).ok().map(Cow::into_owned)
}
