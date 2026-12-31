//! What storage and actions work with. What goes to a client is in [`clip_api::model`].
use serde::{Deserialize, Serialize};

pub use clip_api::model::{
    EntryDetails, EntryKind, EntrySummary, EntryThumbnail, FilePreview, ImageMetadata,
    OperationResult, status,
};

/// Inverse of [`kind_label`].
pub(crate) fn kind_from_label(label: &str) -> Option<EntryKind> {
    EntryKind::ALL
        .into_iter()
        .find(|kind| kind_label(*kind) == label)
}

/// How a kind is stored, which is not how it is sent.
pub(crate) fn kind_label(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Text => "Text",
        EntryKind::Link => "Link",
        EntryKind::Image => "Image",
        EntryKind::Files => "Files",
        EntryKind::Html => "Html",
        EntryKind::Json => "Json",
        EntryKind::Color => "Color",
        EntryKind::Binary => "Binary",
    }
}

/// An operation that is done, under a new id.
pub(crate) fn completed(action: &str, message: &str) -> OperationResult {
    OperationResult::with_id(
        format!("operation-{}", uuid::Uuid::new_v4()),
        action,
        status::COMPLETED,
        message,
    )
}

/// Shared history request; storage and native search use the same paging policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryQuery {
    pub query: String,
    pub generation: u64,
    pub offset: usize,
    pub limit: usize,
    pub collapse_self_echoes: bool,
}

/// Retain only the page, but exhaust the input for totals and per-row effects.
/// The caller supplies its limit policy; zero limits and overflowing offsets
/// must still visit every row. Items can be borrowed, with no `Clone` bound.
pub(crate) fn paginate<T>(
    mut matches: impl Iterator<Item = T>,
    offset: usize,
    limit: usize,
) -> (Vec<T>, usize) {
    let mut matched = 0;
    let page = matches
        .by_ref()
        .inspect(|_| matched += 1)
        .skip(offset)
        .take(limit)
        .collect();
    matched += matches.count();
    (page, matched)
}

/// A page as storage gives it. A client gets a [`clip_api::replies::History`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    /// SQL count in the same owner-serialized snapshot as this page.
    pub total: usize,
    pub revision: u64,
    pub generation: u64,
    pub current: Option<EntrySummary>,
    pub entries: Vec<EntrySummary>,
    pub has_more: bool,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementResult {
    pub entry: EntryDetails,
    pub selection_published: bool,
    pub publication_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendStatus {
    pub available: bool,
    pub engine: String,
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::{EntryKind, kind_from_label, kind_label};

    #[test]
    fn stored_kind_labels_round_trip_and_reject_unknown_values() {
        for kind in EntryKind::ALL {
            assert_eq!(kind_from_label(kind_label(kind)), Some(kind));
        }
        for unknown in ["", "text", "Unknown"] {
            assert_eq!(kind_from_label(unknown), None);
        }
    }
}
