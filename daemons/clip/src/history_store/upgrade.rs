//! Taking over a history of layout 1 or 2, the ones with a full-text index.
//!
//! The engine refuses to open a file that names an index it was not built with, and this
//! daemon is built without that one. So it reads such a file through a [`PageCodec`],
//! which shows it an ordinary index instead. The entries are copied to a new file, large
//! contents to files of their own, and the new file takes the place of the old one, which
//! is then gone with all that was left of the index. The old file is only read, also its
//! log after a crash; until the new one is complete, nothing happens to it.
//!
//! This can go when no history from before January 2027 is left.
use super::{
    ArtifactRecord, InlineEchoRecord, StorePolicy,
    contents::{Contents, INLINE_BYTES, Pending},
    engine::{APP_ID, Engine, IDENTITY, in_range, sql_int, unreadable},
    replacement,
};
use crate::backend::{BackendError, BackendResult, invalid_data, operation_error};
use std::{num::NonZero, path::Path, sync::Arc};
use turso::{
    core::{
        self, CompletionError, Connection, Database, LimboError, Numeric, OpenOptions, PageCodec,
        PageCodecContext, PageCodecId, SqliteDialect, UnixIO, Value,
    },
    params,
};

/// The row of the schema for the index, as the engine wrote it down: type, name, table,
/// no root page, statement.
const BEFORE: &[u8] =
    b"indexsearch_gramssearch_contentCREATE INDEX search_grams ON search_content ";
const INDEX: &[u8] =
    b"USING fts (indexed_content) WITH (tokenizer = 'ngram', min_gram = 3, max_gram = 3)";
/// What is shown instead, filled up with spaces.
const SHOWN: &[u8] = b"(indexed_content)";
/// The type of a page with rows of a table, the only one that has the schema.
const TABLE_LEAF: u8 = 0x0d;

struct WithoutIndex;
impl PageCodec for WithoutIndex {
    fn codec_id(&self) -> PageCodecId {
        PageCodecId::new(*b"clip-without-fts")
    }
    fn required_reserved_bytes(&self) -> u8 {
        0
    }
    fn encode_page(&self, _: PageCodecContext, _: &[u8], _: &mut [u8]) -> core::Result<()> {
        Err(LimboError::InternalError(
            "An old history is only read".into(),
        ))
    }
    fn decode_page(
        &self,
        page: PageCodecContext,
        input: &[u8],
        output: &mut [u8],
    ) -> core::Result<()> {
        output.copy_from_slice(input);
        let header = if page.page_no == 1 { 100 } else { 0 };
        if output.get(header) == Some(&TABLE_LEAF) {
            while let Some(at) = find(output, &[BEFORE, INDEX].concat()) {
                let index = &mut output[at + BEFORE.len()..][..INDEX.len()];
                index.fill(b' ');
                index[..SHOWN.len()].copy_from_slice(SHOWN);
            }
        }
        Ok(())
    }
}

fn find(bytes: &[u8], wanted: &[u8]) -> Option<usize> {
    bytes.windows(wanted.len()).position(|it| it == wanted)
}

/// An old history, open for reading.
pub(super) struct Old(Arc<Connection>);

impl Old {
    /// Fails if `path` is anything else.
    pub fn open(path: &Path) -> BackendResult<Self> {
        let path = path
            .to_str()
            .ok_or_else(|| invalid_data("History path must be UTF-8"))?;
        let codec: Arc<dyn PageCodec> = Arc::new(WithoutIndex);
        let options = OpenOptions::new(Arc::new(SqliteDialect)).page_codec(Some(codec.clone()));
        let database = Database::open(
            Arc::new(UnixIO::new().map_err(operation_error)?),
            path,
            options,
        )
        .map_err(read_error)?;
        let old = Self(
            database
                .connect_with_page_codec(codec)
                .map_err(read_error)?,
        );
        let version = old.number("PRAGMA user_version")?;
        if old.number("PRAGMA application_id")? != APP_ID || !matches!(version, 1 | 2) {
            return Err(invalid_data("Not a history of an earlier layout"));
        }
        let identity = old.rows("SELECT identity FROM store_meta WHERE id=1", vec![])?;
        if identity.first().and_then(|row| row[0].to_text()) != Some(IDENTITY) {
            return Err(invalid_data("Unrecognized history database identity"));
        }
        Ok(old)
    }

    /// Copy everything to a new file, and put that in the place of the one at `path`. If that
    /// fails, no content file is left.
    pub fn take_over(self, path: &Path, contents: &Contents) -> BackendResult<()> {
        let started = std::time::Instant::now();
        let new = Engine::create(&replacement::begin(path)?)?;
        self.copy_settings(&new)?;
        let entries = self.rows(
            "SELECT id,echo_source_id FROM entries ORDER BY recency",
            vec![],
        )?;
        let mut files = Vec::new();
        // Nothing depends on this file yet, so the steps only bound its log.
        for some in entries.chunks(500) {
            new.exec("BEGIN IMMEDIATE", ())?;
            for entry in some {
                files.extend(self.copy_entry(&new, text(&entry[0])?, contents)?);
            }
            new.exec("COMMIT", ())?;
        }
        for entry in &entries {
            if let Some(source) = entry[1].to_text() {
                new.exec(
                    "UPDATE entries SET echo_source_id=?1 WHERE id=?2",
                    params![source, text(&entry[0])?],
                )?;
            }
        }
        for row in self.rows("SELECT entry_id,path FROM entry_artifacts", vec![])? {
            new.exec(
                "INSERT INTO entry_artifacts(entry_id,path) VALUES(?1,?2)",
                params![text(&row[0])?, text(&row[1])?],
            )?;
        }
        // Closed before the exchange: the engine must not hold the old file any longer.
        drop(self);
        new.close()?;
        let decided = replacement::decide(path, replacement::READY);
        if decided
            .as_ref()
            .map_or_else(BackendError::is_uncertain, |()| true)
        {
            files.into_iter().for_each(Pending::keep);
        }
        decided?;
        replacement::finish(path)?;
        tracing::info!(
            entries = entries.len(),
            milliseconds = started.elapsed().as_millis(),
            "The clipboard history was moved to its new layout"
        );
        Ok(())
    }

    fn copy_settings(&self, new: &Engine) -> BackendResult<()> {
        for row in self.rows("SELECT revision,sequence FROM store_meta", vec![])? {
            new.exec(
                "UPDATE store_meta SET revision=?1,sequence=?2",
                params![integer(&row[0])?, integer(&row[1])?],
            )?;
        }
        for row in self.rows(
            "SELECT max_entries,max_favorites,max_entry_bytes,max_total_bytes FROM effective_policy",
            vec![],
        )? {
            // Limits that are out of range are lost, as in the new layout.
            let limits = StorePolicy {
                admission: false,
                max_entries: integer(&row[0])?.try_into().unwrap_or(u32::MAX),
                max_favorites: integer(&row[1])?.try_into().unwrap_or(u32::MAX),
                max_entry_bytes: integer(&row[2])?.try_into().unwrap_or(0),
                max_total_bytes: integer(&row[3])?.try_into().unwrap_or(0),
                ..StorePolicy::default()
            };
            match limits.check() {
                Ok(()) => new.set_policy(&limits)?,
                Err(error) => {
                    tracing::warn!(%error, "The clipboard history gets the default limits");
                }
            }
        }
        for row in self.rows(
            "SELECT path,source_entry_id,image_identity,created_at,device,inode,owner FROM artifacts",
            vec![],
        )? {
            new.put_artifact(&ArtifactRecord {
                path: text(&row[0])?.into(),
                source_entry_id: text(&row[1])?.into(),
                image_identity: text(&row[2])?.into(),
                created_at: in_range(integer(&row[3])?)?,
                device: integer(&row[4])?.cast_unsigned(),
                inode: integer(&row[5])?.cast_unsigned(),
                owner: in_range(integer(&row[6])?)?,
            })?;
        }
        for row in self.rows(
            "SELECT source_entry_id,image_identity,created_at FROM inline_echoes",
            vec![],
        )? {
            new.put_inline_echo(&InlineEchoRecord {
                source_entry_id: text(&row[0])?.into(),
                image_identity: text(&row[1])?.into(),
                created_at: in_range(integer(&row[2])?)?,
            })?;
        }
        Ok(())
    }

    /// One at a time: an entry may have 64 MiB. Returns the file of a large content.
    fn copy_entry(
        &self,
        new: &Engine,
        id: &str,
        contents: &Contents,
    ) -> BackendResult<Option<Pending>> {
        let rows = self.rows(
            "SELECT e.revision,e.favorite,e.recency,e.mime,e.resolved_mime,e.byte_size,e.digest,e.preview,e.kind,p.bytes FROM entries e JOIN payloads p ON p.entry_id=e.id WHERE e.id=?1",
            vec![Value::build_text(id.to_owned())],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Clipboard payload is missing"))?;
        let bytes = blob(&row[9])?;
        let file = (bytes.len() > INLINE_BYTES)
            .then(|| contents.write(bytes))
            .transpose()?;
        new.exec(
            "INSERT INTO entries(id,revision,favorite,recency,mime,resolved_mime,byte_size,digest,preview,kind,searchable,file) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                id,
                integer(&row[0])?,
                integer(&row[1])?,
                integer(&row[2])?,
                text(&row[3])?,
                text(&row[4])?,
                sql_int(bytes.len()),
                blob(&row[6])?,
                text(&row[7])?,
                text(&row[8])?,
                i64::from(std::str::from_utf8(bytes).is_ok()),
                file.as_ref().map(|file| file.name().to_owned())
            ],
        )?;
        if file.is_none() {
            new.exec(
                "INSERT INTO payloads(n,bytes) SELECT n,?2 FROM entries WHERE id=?1",
                params![id, bytes],
            )?;
        }
        Ok(file)
    }

    fn rows(&self, sql: &str, values: Vec<Value>) -> BackendResult<Vec<Vec<Value>>> {
        let mut statement = self.0.prepare(sql).map_err(read_error)?;
        for (index, value) in values.into_iter().enumerate() {
            let index = NonZero::<usize>::MIN.saturating_add(index);
            statement.bind_at(index, value).map_err(operation_error)?;
        }
        statement.run_collect_rows().map_err(read_error)
    }

    fn number(&self, sql: &str) -> BackendResult<i64> {
        let rows = self.rows(sql, vec![])?;
        integer(
            rows.first()
                .and_then(|row| row.first())
                .ok_or_else(|| invalid_data("Missing history metadata"))?,
        )
    }
}

/// Whatever keeps an old history from being read is damage, unless it may pass.
fn read_error(error: LimboError) -> BackendError {
    match error {
        LimboError::Busy
        | LimboError::BusySnapshot
        | LimboError::TableLocked
        | LimboError::LockingError(_)
        | LimboError::Interrupt
        | LimboError::OutOfMemory
        | LimboError::DatabaseFull
        | LimboError::IoBackendUnavailable(_)
        | LimboError::CompletionError(
            CompletionError::IOError(..)
            | CompletionError::RustixIOError(_)
            | CompletionError::Aborted
            | CompletionError::ShortWrite,
        ) => operation_error(error),
        _ => unreadable(&error.to_string()),
    }
}

fn text(value: &Value) -> BackendResult<&str> {
    value
        .to_text()
        .ok_or_else(|| invalid_data("Unexpected value in an old history"))
}
fn blob(value: &Value) -> BackendResult<&[u8]> {
    value
        .to_blob()
        .ok_or_else(|| invalid_data("Unexpected value in an old history"))
}
fn integer(value: &Value) -> BackendResult<i64> {
    match value {
        Value::Numeric(Numeric::Integer(value)) => Ok(*value),
        _ => Err(invalid_data("Unexpected value in an old history")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history_store::{HistoryStore, files::sidecar},
        model::HistoryQuery,
    };
    use std::{fs, io::Read, os::unix::fs::PermissionsExt, path::PathBuf};

    const DATABASE: &[u8] = include_bytes!("../../test_support/history-v2/history.db.gz");
    const LOG: &[u8] = include_bytes!("../../test_support/history-v2/history.db-wal.gz");

    fn unpacked(bytes: &[u8]) -> Vec<u8> {
        let mut result = Vec::new();
        let mut reader = flate2::read::GzDecoder::new(bytes);
        reader.read_to_end(&mut result).unwrap();
        result
    }
    /// The old history as its daemon left it when it was killed.
    fn old_history(directory: &Path) -> PathBuf {
        let path = directory.join("history.db");
        fs::write(&path, unpacked(DATABASE)).unwrap();
        fs::write(sidecar(&path, "-wal"), unpacked(LOG)).unwrap();
        path
    }
    fn found(store: &HistoryStore, text: &str) -> Vec<(bool, String, Vec<u8>)> {
        let query = HistoryQuery {
            query: text.into(),
            generation: 0,
            offset: 0,
            limit: 100,
            collapse_self_echoes: false,
        };
        let page = store.query(query).unwrap();
        page.entries
            .iter()
            .map(|entry| {
                let stored = store.get(&entry.id, Some(entry.revision)).unwrap();
                assert_eq!(stored.bytes().len() as u64, entry.byte_size);
                (entry.favorite, stored.mime.clone(), stored.bytes().to_vec())
            })
            .collect()
    }
    /// All that is in the folder, as one text to look through.
    fn on_disk(directory: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for file in fs::read_dir(directory).unwrap() {
            let path = file.unwrap().path();
            if path.is_dir() {
                all.extend(on_disk(&path));
            } else {
                all.extend(path.file_name().unwrap().as_encoded_bytes());
                all.extend(fs::read(&path).unwrap());
            }
        }
        all
    }
    fn assert_taken_over(path: &Path) {
        let store = HistoryStore::open(path).unwrap();
        let all = found(&store, "");
        let starts: Vec<(bool, &str, &[u8], usize)> = all
            .iter()
            .map(|(favorite, mime, bytes)| {
                (
                    *favorite,
                    mime.as_str(),
                    &bytes[..bytes.len().min(18)],
                    bytes.len(),
                )
            })
            .collect();
        let expected: Vec<(bool, &str, &[u8], Option<usize>)> = vec![
            (true, "text/plain", b"made-up pinned ent", None),
            (false, "text/plain", b"made-up newest ent", None),
            (
                false,
                "application/octet-stream",
                &all[2].2[..18],
                Some(80_000),
            ),
            (false, "text/uri-list", b"file:///nonexisten", None),
            (
                false,
                "application/octet-stream",
                b"\0\xff\r\nbinary",
                Some(10),
            ),
            (false, "image/png", b"made-up image byte", None),
            (false, "text/plain", b"made-up large entr", Some(65_535)),
            (false, "text/plain", b"made-up large entr", Some(70_020)),
            (false, "text/plain", b"made-up first entr", None),
        ];
        assert_eq!(starts.len(), expected.len());
        for (is, expected) in starts.iter().zip(expected) {
            assert_eq!((is.0, is.1, is.2), (expected.0, expected.1, expected.2));
            assert_eq!(is.3, expected.3.unwrap_or(is.3));
        }
        assert!(all[7].2.ends_with(b" tail-of-large-entry"));
        for (text, count) in [
            ("αβγ", 1),
            ("tail-of-large", 2),
            ("write-ahead", 1),
            ("image", 2),
        ] {
            assert_eq!(found(&store, text).len(), count, "{text}");
        }
        assert_eq!(store.artifacts().unwrap().len(), 1);
        assert_eq!(store.artifact_references().unwrap().len(), 1);
        assert_eq!(store.inline_echoes().unwrap().len(), 1);
        assert!(!store.policy().unwrap().admission);

        let directory = path.parent().unwrap();
        let contents = sidecar(path, "-contents");
        let files: Vec<_> = fs::read_dir(&contents)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(files.len(), 2, "one for each content above 64 KiB");
        for file in files {
            let mode = file.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mode = fs::metadata(&contents).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        store.shutdown().unwrap();
        drop(store);
        let left = on_disk(directory);
        for gone in [
            "deletedmarker",
            "search_grams",
            "search_content",
            "-ready",
            "-new",
        ] {
            assert!(find(&left, gone.as_bytes()).is_none(), "{gone} is left");
        }
    }

    #[test]
    fn a_history_with_an_index_is_taken_over_whole_and_only_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = old_history(directory.path());
        assert!(find(&on_disk(directory.path()), b"deletedmarker").is_some());
        assert_taken_over(&path);
        let before = fs::read(&path).unwrap();
        assert_taken_over(&path);
        assert_eq!(fs::read(&path).unwrap().len(), before.len());
    }

    /// The history without its log, as after a clean stop, and marked as the layout before.
    #[test]
    fn the_first_layout_is_taken_over_like_the_second() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        for version in [2, 1] {
            let mut bytes = unpacked(DATABASE);
            assert_eq!(bytes[60..64], [0, 0, 0, 2]);
            bytes[63] = version;
            fs::write(&path, bytes).unwrap();
            let _ = fs::remove_file(sidecar(&path, "-wal"));
            let store = HistoryStore::open(&path).unwrap();
            assert_eq!(found(&store, "").len(), 5, "layout {version}");
            assert_eq!(found(&store, "pinned").len(), 1);
            store.shutdown().unwrap();
        }
    }

    #[test]
    fn limits_out_of_range_do_not_keep_a_history_from_being_taken_over() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        let mut bytes = unpacked(DATABASE);
        // 1000 entries, 100 favorites, 16 MiB for each and 256 MiB for all.
        let stored = [3, 0xe8, 100, 1, 0, 0, 0, 16, 0, 0, 0];
        let at = find(&bytes, &stored).unwrap();
        bytes[at + 3] = 0x7f;
        fs::write(&path, bytes).unwrap();
        let store = HistoryStore::open(&path).unwrap();
        assert_eq!(store.policy().unwrap(), StorePolicy::default());
        assert_eq!(found(&store, "").len(), 5);
        store.shutdown().unwrap();
    }

    #[test]
    fn a_crash_at_any_step_leaves_one_whole_history() {
        let done = tempfile::tempdir().unwrap();
        let new = old_history(done.path());
        HistoryStore::open(&new).unwrap().shutdown().unwrap();
        // Before the decision there is a part of the new file, with contents nobody names;
        // after it, any part of the old one may still be there.
        for (step, removed) in [
            ("new", &[][..]),
            ("ready", &[]),
            ("ready", &["-wal"]),
            ("ready", &["-wal", ""]),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = old_history(directory.path());
            let contents = sidecar(&path, "-contents");
            fs::create_dir(&contents).unwrap();
            for file in fs::read_dir(sidecar(&new, "-contents")).unwrap() {
                let file = file.unwrap();
                fs::copy(file.path(), contents.join(file.file_name())).unwrap();
            }
            let bytes = fs::read(&new).unwrap();
            if step == "new" {
                fs::write(sidecar(&path, "-new"), &bytes[..bytes.len() / 2]).unwrap();
                fs::write(sidecar(&path, "-new-wal"), b"part of a log").unwrap();
            } else {
                fs::write(sidecar(&path, "-ready"), bytes).unwrap();
            }
            for suffix in removed {
                fs::remove_file(sidecar(&path, suffix)).unwrap();
            }
            assert_taken_over(&path);
        }
    }

    /// A page is changed only where the schema names the index, so what someone copied
    /// stays as it was, even a statement like that one.
    #[test]
    fn a_copied_statement_is_not_the_index() {
        let copied = [b"CREATE INDEX search_grams ON search_content ", INDEX].concat();
        let mut page = vec![0; 4096];
        page[0] = TABLE_LEAF;
        page[1000..1000 + copied.len()].copy_from_slice(&copied);
        let mut shown = vec![0; page.len()];
        let context = PageCodecContext::new(5, core::PageLocation::Database);
        WithoutIndex
            .decode_page(context, &page, &mut shown)
            .unwrap();
        assert_eq!(shown, page);
    }

    #[test]
    fn only_a_history_of_an_earlier_layout_is_taken_over() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        for (at, value) in [(63, 9), (71, 0)] {
            let mut bytes = unpacked(DATABASE);
            bytes[at] = value;
            fs::write(&path, &bytes).unwrap();
            assert!(HistoryStore::open(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    /// Damage is not a reason to begin again and again: nothing is begun, and nothing is left.
    #[test]
    fn a_damaged_old_history_is_refused_and_left_as_it_is() {
        fn everything(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
            let mut all = std::collections::BTreeMap::new();
            for file in fs::read_dir(folder).unwrap() {
                let path = file.unwrap().path();
                if path.is_dir() {
                    all.extend(everything(&path));
                    all.insert(path, Vec::new());
                } else if path.extension().is_none_or(|it| it != "lock") {
                    all.insert(path.clone(), fs::read(path).unwrap());
                }
            }
            all
        }
        // From where on the pages are overwritten; the log has some of them as well.
        for (part, log) in [(2, true), (4, true), (8, true), (2, false), (8, false)] {
            for cut in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let path = old_history(directory.path());
                let mut bytes = fs::read(&path).unwrap();
                let at = bytes.len() / part / 4096 * 4096;
                if cut {
                    bytes.truncate(at);
                } else {
                    bytes[at..].fill(0x5a);
                }
                fs::write(&path, bytes).unwrap();
                if !log {
                    fs::remove_file(sidecar(&path, "-wal")).unwrap();
                }
                let before = everything(directory.path());
                for _ in 0..2 {
                    let error = HistoryStore::open(&path).err();
                    let error = error.unwrap_or_else(|| panic!("1/{part} {log} {cut}: opened"));
                    let kind = crate::backend::BackendErrorKind::Damaged;
                    assert_eq!(error.kind, kind, "1/{part} {log} {cut}: {error}");
                    let after = everything(directory.path());
                    let new: Vec<_> = after
                        .keys()
                        .filter(|it| !before.contains_key(*it))
                        .collect();
                    assert!(new.is_empty(), "1/{part} {log} {cut}: {new:?}");
                    assert!(after == before, "1/{part} {log} {cut}: changed");
                }
            }
        }
    }
}
