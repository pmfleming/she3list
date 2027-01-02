//! Engine-independent history archive, so a storage engine or schema change
//! never forces users to delete history: export with the old build, reset the
//! store, and import with the new one.
//!
//! The archive is JSON Lines: a header, then one entry per line, oldest first
//! within each group (ordinary history, then favorites), so importing in file
//! order preserves display order. Payloads are base64. Archives hold full
//! clipboard content and are written private (0600), never over a file.
use super::{HistoryStore, StorePolicy, contents::INLINE_BYTES};
use crate::{
    backend::{BackendError, BackendResult, MAX_QUERY_LIMIT, invalid_data, operation_error},
    model::HistoryQuery,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{BufRead, BufReader, BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const FORMAT: &str = "clip-daemon-history";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    mime: String,
    favorite: bool,
    bytes: String,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    pub imported: usize,
    /// Entries the current retention or size policy refused.
    pub skipped: usize,
}

impl HistoryStore {
    /// Write every entry to a new private archive at `path`, but those that have lost their
    /// content. Says how many it wrote.
    pub fn export(&self, path: &Path) -> BackendResult<usize> {
        let mut summaries = Vec::new();
        loop {
            let page = self.query(HistoryQuery {
                query: String::new(),
                generation: 0,
                offset: summaries.len(),
                limit: MAX_QUERY_LIMIT,
                collapse_self_echoes: false,
            })?;
            summaries.extend(page.entries);
            if !page.has_more {
                break;
            }
        }
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(operation_error)?;
        let mut out = BufWriter::new(file);
        write_line(
            &mut out,
            &Header {
                format: FORMAT.into(),
                version: VERSION,
            },
        )?;
        // Pages list favorites first, newest first; write oldest first per group.
        let mut lost = 0;
        for summary in summaries.iter().rev() {
            let stored = match self.get(&summary.id, None) {
                // Without its file there is nothing to write. That is no reason to leave the
                // others behind.
                Err(error) if summary.byte_size > INLINE_BYTES as u64 && !self.is_closed() => {
                    tracing::warn!(%error, "An entry without its content is not in the archive");
                    lost += 1;
                    continue;
                }
                stored => stored?,
            };
            write_line(
                &mut out,
                &Entry {
                    mime: stored.mime.clone(),
                    favorite: stored.summary.favorite,
                    bytes: STANDARD.encode(stored.bytes()),
                },
            )?;
        }
        out.flush().map_err(operation_error)?;
        out.get_ref().sync_all().map_err(operation_error)?;
        Ok(summaries.len() - lost)
    }

    /// Insert every archived entry under the store's own retention policy.
    /// Admission is opened only for the import and is always closed again.
    pub fn import(&self, path: &Path) -> BackendResult<ImportReport> {
        let file = OpenOptions::new()
            .read(true)
            .open(path)
            .map_err(operation_error)?;
        let mut lines = BufReader::new(file).lines();
        let header: Header = serde_json::from_str(
            &lines
                .next()
                .ok_or_else(|| invalid_data("History archive is empty"))?
                .map_err(operation_error)?,
        )
        .map_err(|_| invalid_data("History archive header is invalid"))?;
        if header.format != FORMAT || header.version != VERSION {
            return Err(invalid_data("Unsupported history archive format"));
        }
        let policy = self.policy()?;
        self.apply_policy(StorePolicy {
            admission: true,
            ..policy.clone()
        })?;
        let result = self.import_entries(lines);
        let closed = self.apply_policy(StorePolicy {
            admission: false,
            ..policy
        });
        let report = result?;
        closed?;
        Ok(report)
    }

    fn import_entries(
        &self,
        lines: impl Iterator<Item = std::io::Result<String>>,
    ) -> BackendResult<ImportReport> {
        let mut report = ImportReport::default();
        for line in lines {
            let entry: Entry = serde_json::from_str(&line.map_err(operation_error)?)
                .map_err(|_| invalid_data("History archive entry is invalid"))?;
            let bytes = STANDARD
                .decode(entry.bytes)
                .map_err(|_| invalid_data("History archive payload is invalid"))?;
            match self.insert(&entry.mime, &bytes) {
                Ok(summary) => {
                    if entry.favorite && !summary.favorite {
                        self.favorite(&summary.id, summary.revision, true)?;
                    }
                    report.imported += 1;
                }
                Err(error) if is_policy_refusal(&error) => report.skipped += 1,
                Err(error) => return Err(error),
            }
        }
        Ok(report)
    }
}

fn is_policy_refusal(error: &BackendError) -> bool {
    use crate::backend::BackendErrorKind::{InvalidData, TooLarge};
    matches!(error.kind, InvalidData | TooLarge { .. })
}

fn write_line(out: &mut impl Write, value: &impl Serialize) -> BackendResult<()> {
    serde_json::to_writer(&mut *out, value).map_err(operation_error)?;
    out.write_all(b"\n").map_err(operation_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> HistoryStore {
        let store = HistoryStore::open(&dir.join("history.db")).unwrap();
        store
            .apply_policy(StorePolicy {
                admission: true,
                ..StorePolicy::default()
            })
            .unwrap();
        store
    }

    /// Without its content an entry is of no use, but the others are.
    #[test]
    fn an_entry_that_lost_its_content_file_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let source = store(dir.path());
        source.insert("text/plain", &[b'a'; 70_000]).unwrap();
        source.insert("text/plain", b"whole").unwrap();
        let contents = std::fs::read_dir(dir.path().join("history.db-contents"));
        let content = contents.unwrap().next().unwrap().unwrap().path();
        std::fs::remove_file(content).unwrap();
        let archive = dir.path().join("history.jsonl");
        assert_eq!(source.export(&archive).unwrap(), 1);
        let written = std::fs::read_to_string(archive).unwrap();
        assert!(written.contains(&STANDARD.encode(b"whole")));
        source.shutdown().unwrap();
    }

    #[test]
    fn export_then_import_preserves_content_order_and_favorites() {
        let dir = tempfile::tempdir().unwrap();
        let source = store(&dir.path().join("a"));
        let old = source.insert("text/plain", b"old").unwrap();
        source.insert("image/png", &[0, 159, 146, 150]).unwrap();
        source.insert("text/plain", b"new").unwrap();
        source.favorite(&old.id, old.revision, true).unwrap();
        let archive = dir.path().join("history.jsonl");
        assert_eq!(source.export(&archive).unwrap(), 3);
        assert!(source.export(&archive).is_err(), "never overwrites");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&archive).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let target = HistoryStore::open(&dir.path().join("b/history.db")).unwrap();
        let report = target.import(&archive).unwrap();
        assert_eq!(
            report,
            ImportReport {
                imported: 3,
                skipped: 0
            }
        );
        assert!(
            !target.policy().unwrap().admission,
            "admission closed again"
        );
        let page = |store: &HistoryStore| {
            store
                .query(HistoryQuery {
                    query: String::new(),
                    generation: 0,
                    offset: 0,
                    limit: 10,
                    collapse_self_echoes: false,
                })
                .unwrap()
                .entries
                .into_iter()
                .map(|entry| (entry.favorite, entry.preview, entry.byte_size))
                .collect::<Vec<_>>()
        };
        assert_eq!(page(&target), page(&source));
        // Re-importing deduplicates instead of duplicating.
        target.import(&archive).unwrap();
        assert_eq!(page(&target).len(), 3);
    }

    #[test]
    fn foreign_or_corrupt_archives_are_rejected_and_admission_stays_closed() {
        let dir = tempfile::tempdir().unwrap();
        let target = HistoryStore::open(&dir.path().join("history.db")).unwrap();
        for content in [
            "",
            "{\"format\":\"other\",\"version\":1}\n",
            "{\"format\":\"clip-daemon-history\",\"version\":1}\n{\"mime\":\"text/plain\"}\n",
        ] {
            let path = dir.path().join("archive.jsonl");
            std::fs::write(&path, content).unwrap();
            assert!(target.import(&path).is_err(), "{content}");
            assert!(!target.policy().unwrap().admission);
        }
    }
}
