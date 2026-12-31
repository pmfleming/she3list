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
    contents::{Contents, INLINE_BYTES},
    engine::{APP_ID, Engine, IDENTITY, in_range, sql_int},
    replacement,
};
use crate::backend::{BackendResult, invalid_data, operation_error};
use std::{num::NonZero, path::Path, sync::Arc};
use turso::{
    core::{
        self, Connection, Database, LimboError, Numeric, OpenOptions, PageCodec, PageCodecContext,
        PageCodecId, SqliteDialect, UnixIO, Value,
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
        .map_err(operation_error)?;
        let old = Self(
            database
                .connect_with_page_codec(codec)
                .map_err(operation_error)?,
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

    /// Copy everything to a new file, and put that in the place of the one at `path`.
    pub fn take_over(self, path: &Path, contents: &Contents) -> BackendResult<()> {
        let started = std::time::Instant::now();
        let new = Engine::create(&replacement::begin(path)?)?;
        self.copy_settings(&new)?;
        let entries = self.rows(
            "SELECT id,echo_source_id FROM entries ORDER BY recency",
            vec![],
        )?;
        // Nothing depends on this file yet, so the steps only bound its log.
        for some in entries.chunks(500) {
            new.exec("BEGIN IMMEDIATE", ())?;
            for entry in some {
                self.copy_entry(&new, text(&entry[0])?, contents)?;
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
        drop(new.close()?);
        replacement::decide(path)?;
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
            new.set_policy(&StorePolicy {
                admission: false,
                max_entries: in_range(integer(&row[0])?)?,
                max_favorites: in_range(integer(&row[1])?)?,
                max_entry_bytes: in_range(integer(&row[2])?)?,
                max_total_bytes: in_range(integer(&row[3])?)?,
            })?;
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

    /// One at a time: an entry may have 64 MiB.
    fn copy_entry(&self, new: &Engine, id: &str, contents: &Contents) -> BackendResult<()> {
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
        match file {
            Some(file) => file.keep(),
            None => {
                new.exec(
                    "INSERT INTO payloads(n,bytes) SELECT n,?2 FROM entries WHERE id=?1",
                    params![id, bytes],
                )?;
            }
        }
        Ok(())
    }

    fn rows(&self, sql: &str, values: Vec<Value>) -> BackendResult<Vec<Vec<Value>>> {
        let mut statement = self.0.prepare(sql).map_err(operation_error)?;
        for (index, value) in values.into_iter().enumerate() {
            let index = NonZero::<usize>::MIN.saturating_add(index);
            statement.bind_at(index, value).map_err(operation_error)?;
        }
        statement.run_collect_rows().map_err(operation_error)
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
