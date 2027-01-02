//! What storage and actions work with. What goes to a caller is in [`clip_api::model`].
use std::fmt;

use clip_api::{MOST_BESIDE_FILE_BYTES, MOST_FILES_BYTES, model as api};
use shelllist_daemon_core::socket::Secret;

pub use clip_api::{
    model::{
        EntryKind, EntrySummary, EntryThumbnail, FilePreview, ImageMetadata, OperationKind,
        OperationResult, OperationStatus,
    },
    params::{EntryAction, FileSelectionOperation},
};

/// An entry with its content, before it is known who gets it.
#[derive(Clone, PartialEq, Eq)]
pub struct EntryDetails {
    pub entry: EntrySummary,
    pub text: Option<String>,
    pub files: Vec<FilePreview>,
    pub image: Option<ImageMetadata>,
    pub preview_truncated: bool,
}

impl fmt::Debug for EntryDetails {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EntryDetails")
            .field("entry", &self.entry)
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .field("files", &self.files)
            .field("image", &self.image)
            .field("preview_truncated", &self.preview_truncated)
            .finish()
    }
}

impl From<EntryDetails> for api::EntryDetails {
    fn from(details: EntryDetails) -> Self {
        Self {
            entry: details.entry,
            text: details.text.map(Secret::new),
            files: that_fit(details.files),
            image: details.image,
            preview_truncated: details.preview_truncated,
        }
    }
}

/// The files from the first on, as many as an answer has room for. An edit is done when its
/// answer is written, so what is in it must fit.
fn that_fit(files: Vec<FilePreview>) -> Vec<FilePreview> {
    let mut room = MOST_FILES_BYTES;
    let fits = |file: &FilePreview| {
        let bytes = file.uri.len() + file.display_name.len() + MOST_BESIDE_FILE_BYTES;
        room.checked_sub(bytes)
            .inspect(|left| room = *left)
            .is_some()
    };
    files.into_iter().take_while(fits).collect()
}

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

/// An operation as storage knows it. The api counts its states.
pub(crate) fn operation(
    id: String,
    kind: OperationKind,
    status: OperationStatus,
    message: impl Into<String>,
) -> OperationResult {
    OperationResult {
        id,
        kind,
        status,
        message: message.into(),
        path: None,
        warning: None,
        revision: 1,
    }
}

/// An operation that is done, under a new id.
pub(crate) fn completed(kind: OperationKind, message: &str) -> OperationResult {
    let id = format!("operation-{}", uuid::Uuid::new_v4());
    operation(id, kind, OperationStatus::Completed, message)
}

/// The same for what is done with one entry.
pub(crate) fn acted(action: EntryAction, message: &str) -> OperationResult {
    completed(OperationKind::Entry(action), message)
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

/// A page as storage gives it. A caller gets a [`clip_api::model::History`].
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// A page of what a search has found by now, for a caller that comes back for more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    /// Who asks. The next search of the same caller ends this one.
    pub owner: Option<String>,
    pub query: HistoryQuery,
}

/// What a search has found so far. The entries are a page of that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    pub revision: u64,
    pub entries: Vec<EntrySummary>,
    pub current: Option<EntrySummary>,
    /// All that match so far, not only this page.
    pub found: usize,
    pub searched: usize,
    /// How many entries there are to search.
    pub entries_total: usize,
    /// Whether nothing more will be found.
    pub complete: bool,
}

impl SearchPage {
    /// A page of the history itself, where nothing had to be searched.
    pub(crate) fn of_all(page: HistoryPage) -> Self {
        Self {
            revision: page.revision,
            entries: page.entries,
            current: page.current,
            found: page.total,
            searched: page.total,
            entries_total: page.total,
            complete: true,
        }
    }

    /// The page of a finished search that `query` asked for.
    pub(crate) fn into_history(self, query: &HistoryQuery) -> HistoryPage {
        let end = query.offset.saturating_add(self.entries.len());
        let has_more = end < self.found;
        HistoryPage {
            total: self.found,
            revision: self.revision,
            generation: query.generation,
            current: self.current,
            next_offset: (has_more && !self.entries.is_empty()).then_some(end),
            entries: self.entries,
            has_more,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacementResult {
    pub entry: EntryDetails,
    pub selection_published: bool,
    pub publication_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendStatus {
    pub available: bool,
    pub engine: String,
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_kind_labels_round_trip_and_reject_unknown_values() {
        for kind in EntryKind::ALL {
            assert_eq!(kind_from_label(kind_label(kind)), Some(kind));
        }
        for unknown in ["", "text", "Unknown"] {
            assert_eq!(kind_from_label(unknown), None);
        }
    }

    #[test]
    fn an_answer_has_as_many_files_as_it_has_room_for() {
        let file = |bytes: usize| FilePreview {
            display_name: "n".into(),
            uri: "u".repeat(bytes - 1 - MOST_BESIDE_FILE_BYTES),
            exists: false,
            operation: FileSelectionOperation::Copy,
        };
        let fit = |sizes: &[usize]| that_fit(sizes.iter().map(|it| file(*it)).collect()).len();
        let half = MOST_FILES_BYTES / 2;
        assert_eq!(fit(&[half, MOST_FILES_BYTES - half]), 2);
        assert_eq!(fit(&[half, MOST_FILES_BYTES - half + 1]), 1);
        // None after one that is left out, as if it were not there.
        assert_eq!(fit(&[half, MOST_FILES_BYTES, half]), 1);
    }
}
