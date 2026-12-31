use super::{
    ArtifactRecord, InlineEchoRecord, MAX_ENTRY_BYTES, StorePolicy, StoredEntry, current_uid,
};
use crate::{
    backend::{BackendError, BackendResult, EntryTarget, invalid_data, operation_error},
    classification::{INSPECTION_LIMIT, bounded_preview},
    history::content::ResolvedContent,
    model::{EntrySummary, HistoryPage, HistoryQuery, kind_from_label, kind_label},
};
use futures_lite::future::block_on;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use turso::{Connection, IntoParams, Row, params};
const APP_ID: i64 = 0x434c4950;
/// Version 2 stores payload text only in `search_content` (version 1 prefixed
/// the MIME type, so short queries such as `t` matched every entry), and orders
/// `entries_favorite_order` favorites-first so browsing can use it.
const SCHEMA_VERSION: i64 = 2;
const LEGACY_SCHEMA_VERSION: i64 = 1;
const LEGACY_FAVORITE_ORDER: &str =
    "CREATE INDEX entries_favorite_order ON entries(favorite,recency DESC,id)";
const FAVORITE_ORDER: &str =
    "CREATE INDEX entries_favorite_order ON entries(favorite DESC,recency DESC,id)";
const COLUMNS: &str = "e.id,e.revision,e.kind,e.resolved_mime,e.byte_size,e.favorite,e.preview";
const ARTIFACT_COLUMNS: &str =
    "a.path,a.source_entry_id,a.image_identity,a.created_at,a.device,a.inode,a.owner";

/// The store's exclusive owner lock, released on drop.
struct Owner(File);
impl Owner {
    /// Fails while another process (normally the daemon) owns the store.
    fn acquire(path: &Path) -> BackendResult<Self> {
        let (lock, _) = open_private(&sidecar(path, ".lock"))?;
        lock.try_lock()
            .map_err(|_| BackendError::unavailable("History database already has an owner"))?;
        Ok(Self(lock))
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
pub(super) struct Database {
    conn: Connection,
    _database: turso::Database,
    _file: File,
    _owner: Owner,
    path: PathBuf,
    pub(super) blocked: bool,
    /// The entry last put on the clipboard (captured, or restored by us); not
    /// merely the newest row. A deleted current entry leaves nothing current.
    /// Seeded from the newest row at open, since the clipboard outlives restarts.
    current: Option<String>,
}
fn private_file(path: &Path, create_new: bool) -> BackendResult<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(create_new)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)
        .map_err(operation_error)?;
    let meta = file.metadata().map_err(operation_error)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != current_uid() {
        return Err(invalid_data("Unsafe history file ownership or type"));
    }
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(operation_error)?;
    Ok(file)
}
/// Whether `path` exists, without following a symlink at it.
fn exists_unfollowed(path: &Path) -> BackendResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(operation_error(error)),
    }
}
/// Open or create a private file; the flag reports whether it was created.
fn open_private(path: &Path) -> BackendResult<(File, bool)> {
    let created = !exists_unfollowed(path)?;
    Ok((private_file(path, created)?, created))
}
fn protect_sidecars(path: &Path) -> BackendResult<()> {
    for suffix in ["-wal", "-shm"] {
        let side = sidecar(path, suffix);
        if exists_unfollowed(&side)? {
            private_file(&side, false)?;
        }
    }
    Ok(())
}
/// Create the store's directory privately. Symlinked ancestry is rejected
/// rather than trusting a writable redirected store.
fn secure_directory(path: &Path) -> BackendResult<()> {
    let root = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| invalid_data("History database needs a parent directory"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)
        .map_err(operation_error)?;
    for ancestor in root.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if fs::symlink_metadata(ancestor)
            .map_err(operation_error)?
            .file_type()
            .is_symlink()
        {
            return Err(invalid_data("Symlink history directories are not allowed"));
        }
    }
    let meta = fs::symlink_metadata(root).map_err(operation_error)?;
    if !meta.is_dir() || meta.uid() != current_uid() {
        return Err(invalid_data("Unsafe history directory ownership"));
    }
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).map_err(operation_error)
}
fn connect(path: &Path) -> BackendResult<(turso::Database, Connection)> {
    let path = path
        .to_str()
        .ok_or_else(|| invalid_data("History path must be UTF-8"))?;
    let database = block_on(
        turso::Builder::new_local(path)
            .with_io(turso::IoBackend::Syscall)
            .experimental_index_method(true)
            .build(),
    )
    .map_err(operation_error)?;
    let conn = database.connect().map_err(operation_error)?;
    Ok((database, conn))
}
impl Database {
    pub(super) fn open(path: &Path) -> BackendResult<Self> {
        secure_directory(path)?;
        let owner = Owner::acquire(path)?;
        let (file, created) = open_private(path)?;
        let empty = !created && file.metadata().map_err(operation_error)?.len() == 0;
        protect_sidecars(path)?;
        let (database, conn) = connect(path)?;
        let mut db = Self {
            conn,
            _database: database,
            _file: file,
            _owner: owner,
            path: path.to_owned(),
            blocked: false,
            current: None,
        };
        // A crash during first start can leave an empty main file, possibly with a
        // WAL holding only uncommitted frames. With no schema objects it holds no
        // data, so finish initializing it rather than refusing to start forever.
        // A non-empty file is never reinitialized, whatever it contains.
        let fresh = created || (empty && db.scalar("SELECT count(*) FROM sqlite_schema", ())? == 0);
        // Check identity before executing any schema or policy mutations.
        let version = if fresh {
            SCHEMA_VERSION
        } else {
            db.identified_version()?
        };
        db.require_durability()?;
        if fresh {
            db.initialize()?;
        }
        db.validate_schema(version)?;
        if version == LEGACY_SCHEMA_VERSION {
            db.migrate_from_version_1()?;
        }
        // Admission is a live readiness/privacy decision, never restored on restart.
        db.write("UPDATE effective_policy SET admission=0 WHERE id=1", ())?;
        db.current = db
            .rows(
                "SELECT id FROM entries ORDER BY recency DESC,id LIMIT 1",
                (),
            )?
            .first()
            .map(|row| text(row, 0))
            .transpose()?;
        db.policy()?;
        db.revision()?;
        protect_sidecars(path)?;
        Ok(db)
    }
    /// The schema version of a store that proves it is ours.
    fn identified_version(&self) -> BackendResult<i64> {
        let version = self.scalar("PRAGMA user_version", ())?;
        if self.scalar("PRAGMA application_id", ())? != APP_ID
            || !matches!(version, SCHEMA_VERSION | LEGACY_SCHEMA_VERSION)
        {
            return Err(invalid_data(
                "Unrecognized history database identity or schema",
            ));
        }
        let rows = self.rows("SELECT identity FROM store_meta WHERE id=1", ())?;
        if rows.len() != 1 || text(&rows[0], 0)? != "clip-daemon-history-v1" {
            return Err(invalid_data("Unrecognized history database identity"));
        }
        Ok(version)
    }
    fn require_durability(&self) -> BackendResult<()> {
        self.exec("PRAGMA foreign_keys=ON", ())?;
        self.exec("PRAGMA synchronous=FULL", ())?;
        if self.scalar("PRAGMA foreign_keys", ())? != 1
            || self.scalar("PRAGMA synchronous", ())? != 2
        {
            return Err(BackendError::unavailable(
                "History durability settings were not applied",
            ));
        }
        Ok(())
    }
    fn initialize(&mut self) -> BackendResult<()> {
        self.transaction(|db| {
            block_on(db.conn.execute_batch(super::schema::SCHEMA)).map_err(operation_error)?;
            db.exec(&format!("PRAGMA application_id={APP_ID}"), ())?;
            db.exec(&format!("PRAGMA user_version={SCHEMA_VERSION}"), ())?;
            Ok(())
        })
    }
    /// Version 1 searchable text was `lowercase("{mime}\n{text}")`: strip that
    /// prefix in place and re-derive the FTS rows. Its favorite-order index was
    /// ascending on `favorite`, which the favorites-first browse cannot use.
    fn migrate_from_version_1(&mut self) -> BackendResult<()> {
        self.transaction(|db| {
            db.exec("DROP INDEX entries_favorite_order", ())?;
            db.exec(FAVORITE_ORDER, ())?;
            let rows = db.rows(
                "SELECT s.entry_id,e.mime FROM search_content s JOIN entries e ON e.id=s.entry_id",
                (),
            )?;
            for row in rows {
                let (id, mime) = (text(&row, 0)?, text(&row, 1)?);
                // Load documents one at a time; each may be as large as an entry.
                let content = db.rows(
                    "SELECT content FROM search_content WHERE entry_id=?1",
                    [id.as_str()],
                )?;
                let content = text(&content[0], 0)?;
                let Some(content) = content.strip_prefix(&format!("{}\n", mime.to_lowercase()))
                else {
                    continue;
                };
                let (indexed_content, indexed_complete) = indexed_search_content(content);
                db.exec(
                    "UPDATE search_content SET content=?2,indexed_content=?3,indexed_complete=?4 WHERE entry_id=?1",
                    params![id, content, indexed_content, i64::from(indexed_complete)],
                )?;
            }
            db.exec(&format!("PRAGMA user_version={SCHEMA_VERSION}"), ())?;
            Ok(())
        })
    }
    fn validate_schema(&self, version: i64) -> BackendResult<()> {
        // Version tags alone are not permission to trust a partially created or
        // foreign schema. Compare application objects, including constraints and
        // indexes, to this one supported schema. Versions differ only in data
        // layout and one index (see `migrate_from_version_1`), validated per version.
        let mut expected = super::schema::SCHEMA
            .split(';')
            .map(str::trim)
            .filter(|sql| sql.starts_with("CREATE "))
            .map(normalize_schema)
            .collect::<HashSet<_>>();
        debug_assert!(expected.contains(&normalize_schema(FAVORITE_ORDER)));
        if version == LEGACY_SCHEMA_VERSION {
            expected.remove(&normalize_schema(FAVORITE_ORDER));
            expected.insert(normalize_schema(LEGACY_FAVORITE_ORDER));
        }
        // Engine-internal backing objects (Turso's FTS directory tables) are the
        // engine's business: matching their exact DDL would make any engine
        // upgrade reject every existing store. Only our own objects must match.
        let actual = self
            .rows(
                "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '\\_\\_turso\\_internal\\_%' ESCAPE '\\'",
                (),
            )?
            .iter()
            .map(|row| text(row, 0).map(|sql| normalize_schema(&sql)))
            .collect::<BackendResult<HashSet<_>>>()?;
        if actual != expected {
            return Err(invalid_data("Unrecognized or incomplete history schema"));
        }
        let violations = self.rows("PRAGMA foreign_key_check", ())?;
        if !violations.is_empty() {
            return Err(invalid_data(
                "History database referential integrity check failed",
            ));
        }
        Ok(())
    }
    fn exec(&self, sql: &str, params: impl IntoParams) -> BackendResult<u64> {
        block_on(async { self.conn.prepare_cached(sql).await?.execute(params).await })
            .map_err(operation_error)
    }
    fn rows(&self, sql: &str, params: impl IntoParams) -> BackendResult<Vec<Row>> {
        block_on(async {
            let mut statement = self.conn.prepare_cached(sql).await?;
            let mut rows = statement.query(params).await?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await? {
                result.push(row);
            }
            Ok::<_, turso::Error>(result)
        })
        .map_err(operation_error)
    }
    fn scalar(&self, sql: &str, params: impl IntoParams) -> BackendResult<i64> {
        let rows = self.rows(sql, params)?;
        rows.first()
            .ok_or_else(|| invalid_data("Missing history metadata"))
            .and_then(|r| integer(r, 0))
    }
    fn transaction<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> BackendResult<T>,
    ) -> BackendResult<T> {
        if self.blocked {
            return Err(BackendError::uncertain("History storage is fenced"));
        }
        // A failed BEGIN opened nothing, so its error is a definite non-commit.
        self.exec("BEGIN IMMEDIATE", ())?;
        let result = f(self);
        let settled = if result.is_ok() {
            self.exec("COMMIT", ())
                .map_err(|_| "History commit outcome is uncertain; restart required")
                .and_then(|_| {
                    protect_sidecars(&self.path)
                        .map_err(|_| "History sidecar protection failed; restart required")
                })
        } else {
            // A successful explicit ROLLBACK proves this transaction was
            // still open and is now undone, so the error stays definite.
            // If the engine already rolled it back itself, ROLLBACK fails
            // and that is not proof enough: fence as uncertain.
            self.exec("ROLLBACK", ())
                .map(drop)
                .map_err(|_| "History rollback failed; restart required")
        };
        if let Err(message) = settled {
            self.blocked = true;
            return Err(BackendError::uncertain(message));
        }
        result
    }
    /// One statement in its own transaction.
    fn write(&mut self, sql: &str, params: impl IntoParams) -> BackendResult<()> {
        self.transaction(|db| db.exec(sql, params).map(drop))
    }
    fn bump(&self) -> BackendResult<u64> {
        self.exec("UPDATE store_meta SET revision=revision+1 WHERE id=1", ())?;
        self.revision()
    }
    fn sequence(&self) -> BackendResult<i64> {
        self.exec("UPDATE store_meta SET sequence=sequence+1 WHERE id=1", ())?;
        self.scalar("SELECT sequence FROM store_meta WHERE id=1", ())
    }
    pub(super) fn revision(&self) -> BackendResult<u64> {
        in_range(self.scalar("SELECT revision FROM store_meta WHERE id=1", ())?)
    }
    pub(super) fn policy(&self) -> BackendResult<StorePolicy> {
        let rows=self.rows("SELECT admission,max_entries,max_favorites,max_entry_bytes,max_total_bytes FROM effective_policy WHERE id=1",())?;
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Missing history policy"))?;
        Ok(StorePolicy {
            admission: integer(row, 0)? != 0,
            max_entries: unsigned(row, 1)?,
            max_favorites: unsigned(row, 2)?,
            max_entry_bytes: unsigned(row, 3)?,
            max_total_bytes: unsigned(row, 4)?,
        })
    }
    pub(super) fn apply_policy(&mut self, policy: StorePolicy) -> BackendResult<()> {
        if policy.max_entries > 100_000
            || policy.max_favorites > 10_000
            || !(1..=MAX_ENTRY_BYTES).contains(&policy.max_entry_bytes)
            || policy.max_total_bytes == 0
            || i64::try_from(policy.max_total_bytes).is_err()
        {
            return Err(invalid_data("Invalid history retention policy"));
        }
        self.transaction(|db| {
            if db.policy()?==policy { return Ok(()); }
            db.exec("UPDATE effective_policy SET admission=?1,max_entries=?2,max_favorites=?3,max_entry_bytes=?4,max_total_bytes=?5 WHERE id=1",params![i64::from(policy.admission),i64::from(policy.max_entries),i64::from(policy.max_favorites),sql_int(policy.max_entry_bytes),sql_int(policy.max_total_bytes)])?;
            db.retain(&policy,None)?;
            db.bump()?;
            Ok(())
        })
    }
    pub(super) fn summary(&self, id: &str, expected: Option<u64>) -> BackendResult<EntrySummary> {
        let rows = self.rows(
            &format!("SELECT {COLUMNS} FROM entries e WHERE e.id=?1"),
            [id],
        )?;
        let mut summary = decode_summary(
            rows.first()
                .ok_or_else(|| BackendError::not_found("Clipboard entry does not exist"))?,
        )?;
        summary.current = self.current.as_deref() == Some(summary.id.as_str());
        if expected.is_some_and(|r| r != summary.revision) {
            return Err(BackendError::stale("Clipboard entry revision changed"));
        }
        Ok(summary)
    }
    pub(super) fn get(&self, id: &str, expected: Option<u64>) -> BackendResult<StoredEntry> {
        self.read_entry(id, expected, None)
    }
    /// Like `get`, but reads at most `max_bytes` of the payload in SQL, so
    /// previews and action checks never materialize a large BLOB.
    pub(super) fn get_prefix(&self, id: &str, max_bytes: usize) -> BackendResult<StoredEntry> {
        self.read_entry(id, None, Some(max_bytes))
    }
    fn read_entry(
        &self,
        id: &str,
        expected: Option<u64>,
        prefix: Option<usize>,
    ) -> BackendResult<StoredEntry> {
        const PAYLOAD: &str =
            "FROM payloads p JOIN entries e ON e.id=p.entry_id WHERE p.entry_id=?1";
        let summary = self.summary(id, expected)?;
        let (rows, length) = match prefix {
            None => (
                self.rows(&format!("SELECT p.bytes,e.mime {PAYLOAD}"), [id])?,
                summary.byte_size,
            ),
            Some(max_bytes) => (
                self.rows(
                    &format!("SELECT substr(p.bytes,1,?2),e.mime {PAYLOAD}"),
                    params![id, sql_int(max_bytes)],
                )?,
                summary.byte_size.min(max_bytes as u64),
            ),
        };
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Clipboard payload is missing"))?;
        let bytes = row.get::<Vec<u8>>(0).map_err(operation_error)?;
        if bytes.len() as u64 != length {
            return Err(invalid_data("Clipboard payload length mismatch"));
        }
        Ok(StoredEntry {
            summary,
            mime: text(row, 1)?,
            bytes,
        })
    }
    pub(super) fn query(&self, query: HistoryQuery) -> BackendResult<HistoryPage> {
        let needle = query.query.trim().to_lowercase();
        let limit = query.limit.min(crate::backend::MAX_QUERY_LIMIT);
        let current = self.current_summary(query.collapse_self_echoes)?;
        let (filter, gram) = search_filter(&needle);
        let parameters = || {
            params![
                needle.as_str(),
                sql_int(limit + 1),
                sql_int(query.offset),
                i64::from(query.collapse_self_echoes),
                gram.as_str()
            ]
        };
        let rows = self.rows(
            &format!("SELECT {COLUMNS} {filter} ORDER BY e.favorite DESC,e.recency DESC,e.id LIMIT ?2 OFFSET ?3"),
            parameters(),
        )?;
        let total = in_range(self.scalar(
            &format!("SELECT count(*) {filter} AND ?2>=0 AND ?3>=0"),
            parameters(),
        )?)?;
        let has_more = rows.len() > limit;
        let mut entries = rows
            .iter()
            .take(limit)
            .map(decode_summary)
            .collect::<BackendResult<Vec<_>>>()?;
        for entry in &mut entries {
            entry.current = current
                .as_ref()
                .is_some_and(|current| current.id == entry.id);
        }
        let next_offset = if has_more && limit > 0 {
            query.offset.checked_add(entries.len())
        } else {
            None
        };
        Ok(HistoryPage {
            revision: self.revision()?,
            total,
            generation: query.generation,
            current,
            entries,
            has_more,
            next_offset,
        })
    }
    /// The current entry, as the echo-collapsed history shows it.
    fn current_summary(&self, collapse_self_echoes: bool) -> BackendResult<Option<EntrySummary>> {
        let Some(id) = self.current.as_deref() else {
            return Ok(None);
        };
        let rows = self.rows(
            &format!("SELECT {COLUMNS} FROM entries e WHERE e.id=(SELECT CASE WHEN ?2=1 THEN coalesce(echo_source_id,id) ELSE id END FROM entries WHERE id=?1)"),
            params![id, i64::from(collapse_self_echoes)],
        )?;
        let current = rows.first().map(decode_summary).transpose()?;
        Ok(current.map(|summary| EntrySummary {
            current: true,
            ..summary
        }))
    }
    fn allowed_payload(policy: &StorePolicy, bytes: &[u8]) -> BackendResult<()> {
        if bytes.len() as u64 > policy.max_entry_bytes
            || bytes.len() as u64 > policy.max_total_bytes
        {
            return Err(invalid_data(
                "Clipboard entry exceeds effective storage limits",
            ));
        }
        Ok(())
    }
    pub(super) fn insert(&mut self, mime: &str, bytes: &[u8]) -> BackendResult<EntrySummary> {
        let mut summary = self.transaction(|db| db.insert_locked(mime, bytes))?;
        // Only capture and our own publication insert, so this is now on the clipboard.
        self.current = Some(summary.id.clone());
        summary.current = true;
        Ok(summary)
    }
    fn insert_locked(&self, mime: &str, bytes: &[u8]) -> BackendResult<EntrySummary> {
        let policy = self.policy()?;
        if !policy.admission {
            return Err(BackendError::unavailable(
                "Clipboard history admission is closed",
            ));
        }
        Self::allowed_payload(&policy, bytes)?;
        let digest = Sha256::digest(bytes).to_vec();
        // Digest narrows indexed candidates; BLOB equality authorizes deduplication.
        let duplicate = self
            .rows("SELECT e.id FROM entries e JOIN payloads p ON p.entry_id=e.id WHERE e.digest=?1 AND e.mime=?2 AND e.byte_size=?3 AND p.bytes=?4 ORDER BY e.recency DESC LIMIT 1", params![digest.as_slice(), mime, sql_int(bytes.len()), bytes])?
            .first()
            .map(|row| text(row, 0))
            .transpose()?;
        if let Some(id) = &duplicate {
            let existing = self.summary(id, None)?;
            // Re-observing the already-current exact bytes changes nothing.
            // In particular an explicit copy must not invalidate its own
            // revision merely because our capture worker sees publication.
            if existing.current && self.is_newest(id)? {
                return Ok(existing);
            }
        }
        let revision = sql_int(self.bump()?);
        let recency = self.sequence()?;
        let id = match duplicate {
            Some(id) => {
                self.exec(
                    "UPDATE entries SET revision=?1,recency=?2 WHERE id=?3",
                    params![revision, recency, id.as_str()],
                )?;
                id
            }
            None if policy.max_entries == 0 => {
                return Err(invalid_data("Clipboard main history capacity is zero"));
            }
            None => {
                let id = format!("entry-{}", uuid::Uuid::new_v4());
                let content = ResolvedContent::resolve(mime, bytes, MAX_ENTRY_BYTES);
                self.exec("INSERT INTO entries(id,revision,favorite,recency,mime,byte_size,digest,preview,kind,resolved_mime) VALUES(?1,?2,0,?3,?4,?5,?6,?7,?8,?9)", params![id.as_str(), revision, recency, mime, sql_int(bytes.len()), digest, bounded_preview(bytes, INSPECTION_LIMIT), kind_label(content.kind()), content.mime()])?;
                self.write_content(&id, bytes, &content)?;
                id
            }
        };
        self.retain(&policy, Some(&id))?;
        self.summary(&id, None)
    }
    fn is_newest(&self, id: &str) -> BackendResult<bool> {
        Ok(self.scalar(
            "SELECT count(*) FROM entries WHERE id=?1 AND recency=(SELECT max(recency) FROM entries)",
            [id],
        )? == 1)
    }
    /// Record that an existing entry was put back on the clipboard: it becomes
    /// current and newest. Its own revision is unchanged, so a client still
    /// holding it (e.g. after an edit) is not made stale by the copy.
    pub(super) fn promote(&mut self, id: &str) -> BackendResult<()> {
        if self.current.as_deref() == Some(id) && self.is_newest(id)? {
            return Ok(());
        }
        self.transaction(|db| {
            db.summary(id, None)?;
            db.bump()?;
            let recency = db.sequence()?;
            db.exec(
                "UPDATE entries SET recency=?1 WHERE id=?2",
                params![recency, id],
            )?;
            Ok(())
        })?;
        self.current = Some(id.to_owned());
        Ok(())
    }
    /// The clipboard now holds content that is not in history.
    pub(super) fn clear_current(&mut self) -> BackendResult<()> {
        if self.current.take().is_some() {
            self.transaction(|db| db.bump().map(drop))?;
        }
        Ok(())
    }
    fn write_content(
        &self,
        id: &str,
        bytes: &[u8],
        resolved: &ResolvedContent<'_>,
    ) -> BackendResult<()> {
        self.exec(
            "INSERT INTO payloads(entry_id,bytes) VALUES(?1,?2)",
            params![id, bytes],
        )?;
        // Only payload text is searchable; invalid UTF-8 is not lossily decoded.
        // The MIME stays out so that queries such as `t` or `/` don't match
        // every entry.
        let text = std::str::from_utf8(bytes).ok();
        let content = text.unwrap_or("").to_lowercase();
        let (indexed_content, indexed_complete) = indexed_search_content(&content);
        self.exec("INSERT INTO search_content(entry_id,content,indexed_content,indexed_complete) VALUES(?1,?2,?3,?4)",params![id,content.as_str(),indexed_content,i64::from(indexed_complete)])?;
        let paths: HashSet<_> = text
            .into_iter()
            .flat_map(str::lines)
            .filter_map(local_path)
            .collect();
        for path in paths {
            self.exec(
                "INSERT INTO entry_artifacts(entry_id,path) VALUES(?1,?2)",
                params![id, path],
            )?;
        }
        if let Some(source) = self.echo_source(id, resolved)? {
            self.exec(
                "UPDATE entries SET echo_source_id=?1 WHERE id=?2",
                params![source, id],
            )?;
        }
        Ok(())
    }
    /// A URI echo is hidden only after checking registered file ownership and
    /// exact image identity; arbitrary user paths never become echo aliases.
    fn echo_source(
        &self,
        id: &str,
        resolved: &ResolvedContent<'_>,
    ) -> BackendResult<Option<String>> {
        let Some((source, path)) = resolved
            .local_image()
            .and_then(|source| Some((source, source.path.to_str()?)))
        else {
            return Ok(None);
        };
        let Some(record) = self.artifact_get(path)? else {
            return Ok(None);
        };
        let echoes = record.source_entry_id != id
            && self.scalar(
                "SELECT count(*) FROM entries WHERE id=?1",
                [record.source_entry_id.as_str()],
            )? == 1
            && source
                .path
                .symlink_metadata()
                .is_ok_and(|m| record.describes(&m))
            && source.identity().as_deref() == Some(record.image_identity.as_str());
        Ok(echoes.then_some(record.source_entry_id))
    }
    pub(super) fn replace(
        &mut self,
        id: &str,
        expected: u64,
        mime: &str,
        bytes: &[u8],
    ) -> BackendResult<EntrySummary> {
        self.transaction(|db| {
            db.summary(id,Some(expected))?;
            let policy=db.policy()?;
            Self::allowed_payload(&policy,bytes)?;
            let revision=db.bump()?;
            let content=ResolvedContent::resolve(mime,bytes,MAX_ENTRY_BYTES);
            db.exec("UPDATE entries SET revision=?1,mime=?2,byte_size=?3,digest=?4,preview=?5,kind=?6,resolved_mime=?9,echo_source_id=NULL WHERE id=?7 AND revision=?8",params![sql_int(revision),mime,sql_int(bytes.len()),Sha256::digest(bytes).to_vec(),bounded_preview(bytes,INSPECTION_LIMIT),kind_label(content.kind()),id,sql_int(expected),content.mime()])?;
            db.exec("UPDATE entries SET echo_source_id=NULL WHERE echo_source_id=?1",[id])?;
            for table in ["payloads", "search_content", "entry_artifacts"] {
                db.exec(&format!("DELETE FROM {table} WHERE entry_id=?1"), [id])?;
            }
            db.write_content(id,bytes,&content)?;
            db.retain(&policy,Some(id))?;
            db.summary(id,None)
        })
    }
    pub(super) fn favorite(&mut self, id: &str, expected: u64, value: bool) -> BackendResult<()> {
        self.transaction(|db| {
            let summary = db.summary(id, Some(expected))?;
            if summary.favorite == value {
                return Ok(());
            }
            let policy = db.policy()?;
            let capacity = if value {
                policy.max_favorites
            } else {
                policy.max_entries
            };
            if capacity == 0 {
                return Err(invalid_data("Requested history category has zero capacity"));
            }
            let revision = db.bump()?;
            db.exec(
                "UPDATE entries SET favorite=?1,revision=?2 WHERE id=?3 AND revision=?4",
                params![i64::from(value), sql_int(revision), id, sql_int(expected)],
            )?;
            db.retain(&policy, Some(id))
        })
    }
    pub(super) fn remove_many(&mut self, targets: &[EntryTarget]) -> BackendResult<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let values = (0..targets.len())
            .map(|index| format!("(?{},?{})", index * 2 + 1, index * 2 + 2))
            .collect::<Vec<_>>()
            .join(",");
        let cte = format!("WITH targets(id,revision) AS (VALUES {values})");
        let bindings = || {
            turso::params_from_iter(targets.iter().flat_map(|target| {
                [
                    turso::Value::Text(target.opaque_id.clone()),
                    turso::Value::Integer(sql_int(target.expected_revision)),
                ]
            }))
        };
        let expected = sql_int(targets.len());
        self.transaction(|db| {
            let matching = |join: &str| {
                db.scalar(
                    &format!("{cte} SELECT count(*) FROM targets t JOIN entries e ON {join}"),
                    bindings(),
                )
            };
            if matching("e.id=t.id AND e.revision=t.revision")? != expected {
                return Err(if matching("e.id=t.id")? != expected {
                    BackendError::not_found("Clipboard entry does not exist")
                } else {
                    BackendError::stale("Clipboard entry revision changed")
                });
            }
            db.exec(
                &format!("{cte} DELETE FROM entries WHERE id IN (SELECT id FROM targets)"),
                bindings(),
            )?;
            db.bump().map(drop)
        })
    }
    pub(super) fn wipe(&mut self) -> BackendResult<()> {
        self.transaction(|db| {
            db.exec("DELETE FROM entries", ())?;
            db.exec("DELETE FROM inline_echoes", ())?;
            db.bump().map(drop)
        })
    }
    // All eviction decisions are SQL metadata queries. Favorites are evicted last
    // for the global byte budget; category limits are independent. The mutation
    // target is protected, or the transaction fails rather than losing its result.
    fn retain(&self, policy: &StorePolicy, protected: Option<&str>) -> BackendResult<()> {
        let protected = protected.unwrap_or("");
        self.exec(
            "DELETE FROM entries WHERE byte_size>?1 AND id<>?2",
            params![sql_int(policy.max_entry_bytes), protected],
        )?;
        for (favorite, limit) in [(0, policy.max_entries), (1, policy.max_favorites)] {
            self.exec("DELETE FROM entries WHERE id IN (SELECT id FROM entries WHERE favorite=?1 ORDER BY (id=?2) DESC,recency DESC,id LIMIT -1 OFFSET ?3)",params![favorite,protected,i64::from(limit)])?;
        }
        // Running total supports set-based byte retention without payload reads.
        self.exec("DELETE FROM entries WHERE id IN (SELECT id FROM (SELECT id,sum(byte_size) OVER (ORDER BY (id=?1) DESC,favorite DESC,recency DESC,id ROWS UNBOUNDED PRECEDING) AS running FROM entries) WHERE running>?2)",params![protected,sql_int(policy.max_total_bytes)])?;
        if !protected.is_empty() {
            self.summary(protected, None)?;
        }
        Ok(())
    }
    fn artifact_rows(
        &self,
        filter: &str,
        params: impl IntoParams,
    ) -> BackendResult<Vec<ArtifactRecord>> {
        self.rows(
            &format!("SELECT {ARTIFACT_COLUMNS} FROM artifacts a {filter}"),
            params,
        )?
        .iter()
        .map(decode_artifact)
        .collect()
    }
    pub(super) fn artifacts(&self) -> BackendResult<Vec<ArtifactRecord>> {
        self.artifact_rows("ORDER BY a.path", ())
    }
    pub(super) fn artifact_get(&self, path: &str) -> BackendResult<Option<ArtifactRecord>> {
        Ok(self
            .artifact_rows("WHERE a.path=?1", [path])?
            .into_iter()
            .next())
    }
    pub(super) fn artifact_candidates(
        &self,
        before: u64,
        limit: usize,
    ) -> BackendResult<Vec<ArtifactRecord>> {
        self.artifact_rows("WHERE a.created_at<=?1 AND NOT EXISTS (SELECT 1 FROM entries e WHERE e.id=a.source_entry_id) AND NOT EXISTS (SELECT 1 FROM entry_artifacts ea WHERE ea.path=a.path) ORDER BY a.created_at,a.path LIMIT ?2",params![sql_int(before),sql_int(limit.min(4096))])
    }
    pub(super) fn register_artifact(&mut self, record: ArtifactRecord) -> BackendResult<()> {
        let path = utf8_path(&record.path)?;
        if !Path::new(path).is_absolute()
            || path.len() > 32768
            || !valid_echo_metadata(
                &record.image_identity,
                &record.source_entry_id,
                record.created_at,
            )
        {
            return Err(invalid_data("Invalid artifact metadata"));
        }
        self.transaction(|db| {
            if db.scalar("SELECT count(*) FROM artifacts",())?>=4096 && db.scalar("SELECT count(*) FROM artifacts WHERE path=?1",[path])?==0 { return Err(invalid_data("Artifact registry is full")); }
            db.exec("INSERT INTO artifacts(path,source_entry_id,image_identity,created_at,device,inode,owner) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(path) DO UPDATE SET source_entry_id=excluded.source_entry_id,image_identity=excluded.image_identity,created_at=excluded.created_at,device=excluded.device,inode=excluded.inode,owner=excluded.owner",params![path,record.source_entry_id,record.image_identity,sql_int(record.created_at),record.device.cast_signed(),record.inode.cast_signed(),i64::from(record.owner)]).map(drop)
        })
    }
    pub(super) fn forget_artifact(&mut self, path: &Path) -> BackendResult<()> {
        self.write("DELETE FROM artifacts WHERE path=?1", [utf8_path(path)?])
    }
    pub(super) fn artifact_references(&self) -> BackendResult<HashSet<PathBuf>> {
        self.rows("SELECT a.path FROM artifacts a WHERE EXISTS (SELECT 1 FROM entries e WHERE e.id=a.source_entry_id) OR EXISTS (SELECT 1 FROM entry_artifacts ea WHERE ea.path=a.path)",())?.iter().map(|r|text(r,0).map(PathBuf::from)).collect()
    }
    pub(super) fn inline_echoes(&self) -> BackendResult<Vec<InlineEchoRecord>> {
        self.rows("SELECT source_entry_id,image_identity,created_at FROM inline_echoes ORDER BY image_identity",())?.iter().map(|r|Ok(InlineEchoRecord {source_entry_id:text(r,0)?,image_identity:text(r,1)?,created_at:unsigned(r,2)?})).collect()
    }
    pub(super) fn register_inline_echo(&mut self, record: InlineEchoRecord) -> BackendResult<()> {
        if !valid_echo_metadata(
            &record.image_identity,
            &record.source_entry_id,
            record.created_at,
        ) {
            return Err(invalid_data("Invalid inline echo metadata"));
        }
        self.transaction(|db|{
            db.exec("INSERT INTO inline_echoes(image_identity,source_entry_id,created_at) VALUES(?1,?2,?3) ON CONFLICT(image_identity) DO UPDATE SET source_entry_id=excluded.source_entry_id,created_at=excluded.created_at",params![record.image_identity,record.source_entry_id,sql_int(record.created_at)])?;
            db.exec("DELETE FROM inline_echoes WHERE image_identity IN (SELECT image_identity FROM inline_echoes ORDER BY created_at DESC,image_identity LIMIT -1 OFFSET 4096)",()).map(drop)
        })
    }
    pub(super) fn clear_inline_echoes(&mut self) -> BackendResult<()> {
        self.write("DELETE FROM inline_echoes", ())
    }
    pub(super) fn shutdown(&mut self) -> BackendResult<()> {
        if self.blocked {
            return Err(BackendError::unavailable(
                "Fenced history storage cannot confirm clean shutdown",
            ));
        }
        self.write("UPDATE effective_policy SET admission=0 WHERE id=1", ())?;
        let rows = self.rows("PRAGMA wal_checkpoint(TRUNCATE)", ())?;
        let row = rows
            .first()
            .ok_or_else(|| BackendError::unavailable("History checkpoint returned no status"))?;
        if integer(row, 0)? != 0 || integer(row, 1)? != integer(row, 2)? {
            return Err(BackendError::unavailable(
                "History checkpoint was incomplete",
            ));
        }
        protect_sidecars(&self.path)
    }
}
/// Bound native index amplification for huge payloads. They remain fully
/// searchable by SQL verification and are always included as candidates.
fn indexed_search_content(content: &str) -> (&str, bool) {
    if content.len() <= 64 * 1024 {
        (content, true)
    } else {
        ("", false)
    }
}
fn search_gram(needle: &str) -> Option<String> {
    // Every selected trigram is necessary for a literal match. Intersect a
    // bounded set, rather than picking a common prefix that selects the entire
    // catalog. Only generated, quoted alphanumeric terms reach the FTS parser.
    let mut terms = std::collections::BTreeSet::new();
    let grams = needle
        .split(|c: char| !c.is_alphanumeric())
        .flat_map(|word| {
            word.char_indices()
                .zip(word.char_indices().skip(2))
                .map(move |((start, _), (end, last))| &word[start..end + last.len_utf8()])
        });
    for gram in grams {
        terms.insert(gram);
        if terms.len() == 32 {
            break;
        }
    }
    (!terms.is_empty()).then(|| {
        terms
            .into_iter()
            .map(|term| format!("\"{term}\""))
            .collect::<Vec<_>>()
            .join(" AND ")
    })
}
fn normalize_schema(sql: &str) -> String {
    let mut quoted = false;
    sql.trim()
        .trim_end_matches(';')
        .chars()
        .filter(|&c| {
            if c == '\'' {
                quoted = !quoted;
            }
            quoted || !c.is_whitespace()
        })
        .collect()
}
/// The SQL filter for a lowered search needle and its FTS trigram query.
/// Native FTS trigrams narrow literal substring candidates. Very short /
/// punctuation-only queries and large unindexed documents retain exact
/// SQL instr semantics; token syntax is never interpreted from user input.
fn search_filter(needle: &str) -> (String, String) {
    let gram = search_gram(needle);
    let candidates = if gram.is_some() {
        "AND e.id IN (SELECT entry_id FROM search_content WHERE fts_match(indexed_content,?5) UNION ALL SELECT entry_id FROM search_content WHERE indexed_complete=0)"
    } else {
        "AND ?5=''"
    };
    let filter = if needle.is_empty() {
        // Browsing never opens payload or searchable-text rows.
        "FROM entries e WHERE (?4=0 OR e.echo_source_id IS NULL) AND ?1='' AND ?5=''".to_owned()
    } else {
        format!(
            "FROM entries e JOIN search_content s ON s.entry_id=e.id WHERE instr(s.content,?1)>0 AND (?4=0 OR e.echo_source_id IS NULL) {candidates}"
        )
    };
    (filter, gram.unwrap_or_default())
}
/// A `file:` URI line names a local path that the entry references.
fn local_path(line: &str) -> Option<String> {
    let path = url::Url::parse(line.trim()).ok()?.to_file_path().ok()?;
    path.to_str().map(str::to_owned)
}
fn utf8_path(path: &Path) -> BackendResult<&str> {
    path.to_str()
        .ok_or_else(|| invalid_data("Artifact path must be UTF-8"))
}
fn valid_echo_metadata(image_identity: &str, source_entry_id: &str, created_at: u64) -> bool {
    image_identity.len() <= 256 && source_entry_id.len() <= 128 && i64::try_from(created_at).is_ok()
}
/// Move the store and its sidecars aside so the next open starts fresh. Takes
/// the owner lock first, so it refuses while a daemon owns the store. Nothing
/// is deleted: the moved files keep the old history for export or recovery.
pub(super) fn reset(path: &Path) -> BackendResult<Option<PathBuf>> {
    if !path.parent().is_some_and(|parent| parent.is_dir()) {
        return Ok(None);
    }
    let _owner = Owner::acquire(path)?;
    let exists = |path: &Path| fs::exists(path).map_err(operation_error);
    if !exists(path)? {
        return Ok(None);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let backup = sidecar(path, &format!(".reset-{stamp}"));
    if exists(&backup)? {
        return Err(BackendError::unavailable(
            "A reset backup already exists; retry",
        ));
    }
    // Sidecars first: a crash midway leaves the main file, which still opens.
    for suffix in ["-wal", "-shm"] {
        let side = sidecar(path, suffix);
        if exists(&side)? {
            fs::rename(&side, sidecar(&backup, suffix)).map_err(operation_error)?;
        }
    }
    fs::rename(path, &backup).map_err(operation_error)?;
    Ok(Some(backup))
}
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}
/// SQL INTEGER for an unsigned value; validated callers stay below `i64::MAX`.
fn sql_int(value: impl TryInto<i64>) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}
/// A stored INTEGER the schema constrains to the target type's range.
fn in_range<T: TryFrom<i64>>(value: i64) -> BackendResult<T> {
    T::try_from(value).map_err(|_| invalid_data("Stored history value is out of range"))
}
fn text(row: &Row, index: usize) -> BackendResult<String> {
    row.get(index).map_err(operation_error)
}
fn integer(row: &Row, index: usize) -> BackendResult<i64> {
    row.get(index).map_err(operation_error)
}
fn unsigned<T: TryFrom<i64>>(row: &Row, index: usize) -> BackendResult<T> {
    in_range(integer(row, index)?)
}
fn decode_artifact(row: &Row) -> BackendResult<ArtifactRecord> {
    Ok(ArtifactRecord {
        path: PathBuf::from(text(row, 0)?),
        source_entry_id: text(row, 1)?,
        image_identity: text(row, 2)?,
        created_at: unsigned(row, 3)?,
        // Device and inode numbers are stored bit-for-bit in signed columns.
        device: integer(row, 4)?.cast_unsigned(),
        inode: integer(row, 5)?.cast_unsigned(),
        owner: unsigned(row, 6)?,
    })
}
fn decode_summary(row: &Row) -> BackendResult<EntrySummary> {
    Ok(EntrySummary {
        id: text(row, 0)?,
        revision: unsigned(row, 1)?,
        kind: kind_from_label(&text(row, 2)?)
            .ok_or_else(|| invalid_data("Invalid stored entry kind"))?,
        mime: text(row, 3)?,
        byte_size: unsigned(row, 4)?,
        favorite: integer(row, 5)? != 0,
        preview: text(row, 6)?,
        current: false,
    })
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    #[test]
    fn search_grams_are_unicode_literal_deduplicated_and_bounded() {
        for (needle, expected) in [
            ("", None),
            ("a ab !?", None),
            ("abc abcd abc", Some("\"abc\" AND \"bcd\"")),
            ("é界日", Some("\"é界日\"")),
            ("abc!def", Some("\"abc\" AND \"def\"")),
        ] {
            assert_eq!(search_gram(needle).as_deref(), expected);
        }
        let words: Vec<_> = (0..64).rev().map(|n| format!("{n:03}")).collect();
        let expected = (32..64)
            .map(|n| format!("\"{n:03}\""))
            .collect::<Vec<_>>()
            .join(" AND ");
        assert_eq!(
            search_gram(&words.join(" ")).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(search_gram(&"a".repeat(4096)).as_deref(), Some("\"aaa\""));
    }

    #[test]
    fn uncertain_transaction_outcomes_fence_until_restart_recovery() {
        // (case, revision durable after the restart)
        for (case, durable) in [
            ("dangling-sidecar", 1),
            ("lost-commit", 1),
            ("failed-rollback", 0),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("history.db");
            let mut db = Database::open(&path).unwrap();
            let result: BackendResult<()> = match case {
                "dangling-sidecar" => {
                    std::os::unix::fs::symlink("missing", sidecar(&path, "-shm")).unwrap();
                    db.transaction(|db| db.bump().map(drop))
                }
                // Commit reaches the real engine, then the outer commit loses its valid
                // transaction: models an acknowledged storage write with a lost result.
                "lost-commit" => db.transaction(|db| {
                    db.bump()?;
                    db.exec("COMMIT", ()).map(drop)
                }),
                _ => db.transaction(|db| {
                    db.bump()?;
                    db.exec("ROLLBACK", ())?;
                    Err(invalid_data("injected mutation failure"))
                }),
            };
            assert!(result.unwrap_err().is_uncertain(), "{case}");
            assert!(db.blocked);
            assert!(db.apply_policy(StorePolicy::default()).is_err());
            drop(db);
            let _ = fs::remove_file(sidecar(&path, "-shm"));
            let mut db = Database::open(&path).unwrap();
            assert_eq!(db.revision().unwrap(), durable, "{case}");
            db.shutdown().unwrap();
        }
    }
    #[test]
    fn rollback_restores_payload_search_index_and_catalog_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = admitting(&dir.path().join("history.db"));
        let entry = db
            .insert("text/plain", b"searchable rollback needle")
            .unwrap();
        let revision = db.revision().unwrap();
        let result: BackendResult<()> = db.transaction(|db| {
            db.exec("DELETE FROM entries WHERE id=?1", [entry.id.as_str()])?;
            db.bump()?;
            Err(invalid_data("injected failure after indexed delete"))
        });
        assert!(!result.unwrap_err().is_uncertain());
        assert!(!db.blocked);
        assert_eq!(db.revision().unwrap(), revision);
        assert_eq!(
            db.get(&entry.id, None).unwrap().bytes,
            b"searchable rollback needle"
        );
        assert_eq!(total(&db, "needle"), 1);
        db.shutdown().unwrap();
    }
    /// The favorites-first browse order is served by the index, with no sort.
    fn browse_uses_favorite_order(db: &Database) -> bool {
        let plan = db
            .rows(
                "EXPLAIN QUERY PLAN SELECT id FROM entries ORDER BY favorite DESC,recency DESC,id LIMIT 10",
                (),
            )
            .unwrap()
            .iter()
            .map(|row| text(row, 3).unwrap())
            .collect::<Vec<_>>();
        plan.iter()
            .any(|step| step.contains("entries_favorite_order"))
            && !plan
                .iter()
                .any(|step| step.contains("SORTER") || step.contains("TEMP B-TREE"))
    }
    fn total(db: &Database, query: &str) -> usize {
        db.query(HistoryQuery {
            query: query.into(),
            generation: 0,
            offset: 0,
            limit: 10,
            collapse_self_echoes: false,
        })
        .unwrap()
        .total
    }
    fn admitting(path: &Path) -> Database {
        let mut db = Database::open(path).unwrap();
        db.apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
        db
    }
    #[test]
    fn search_matches_payload_text_not_mime() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = admitting(&dir.path().join("history.db"));
        for text in ["alpha", "bravo", "charlie"] {
            db.insert("text/plain", text.as_bytes()).unwrap();
        }
        db.insert("application/octet-stream", &[0xff, 0xfe])
            .unwrap();
        for needle in ["plain", "text", "t", "in", "/", "octet"] {
            assert_eq!(total(&db, needle), 0, "{needle}");
        }
        assert_eq!(total(&db, "a"), 3);
        assert_eq!(total(&db, "rav"), 1);
        db.shutdown().unwrap();
    }
    #[test]
    fn version_one_mime_prefixed_search_text_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let mut db = admitting(&path);
        let small = db.insert("text/plain", b"Alpha").unwrap();
        let large = "needle ".repeat(10_000);
        db.insert("text/plain;charset=utf-8", large.as_bytes())
            .unwrap();
        db.insert("application/octet-stream", &[0xff]).unwrap();
        // Rewrite the store into its version 1 layout.
        db.transaction(|db| {
            for row in db.rows(
                "SELECT e.id,e.mime,s.content FROM entries e JOIN search_content s ON s.entry_id=e.id",
                (),
            )? {
                let legacy = format!("{}\n{}", text(&row, 1)?, text(&row, 2)?).to_lowercase();
                let (indexed, complete) = indexed_search_content(&legacy);
                db.exec(
                    "UPDATE search_content SET content=?2,indexed_content=?3,indexed_complete=?4 WHERE entry_id=?1",
                    params![text(&row, 0)?, legacy.as_str(), indexed, i64::from(complete)],
                )?;
            }
            db.exec("DROP INDEX entries_favorite_order", ())?;
            db.exec(LEGACY_FAVORITE_ORDER, ())?;
            db.exec("PRAGMA user_version=1", ())?;
            Ok(())
        })
        .unwrap();
        assert!(
            !browse_uses_favorite_order(&db),
            "legacy index needs a sorter"
        );
        assert_eq!(total(&db, "plain"), 2);
        db.shutdown().unwrap();
        drop(db);

        let mut db = admitting(&path);
        assert_eq!(
            db.scalar("PRAGMA user_version", ()).unwrap(),
            SCHEMA_VERSION
        );
        assert!(browse_uses_favorite_order(&db));
        for needle in ["plain", "text", "/", "octet"] {
            assert_eq!(total(&db, needle), 0, "{needle}");
        }
        assert_eq!(total(&db, "alpha"), 1);
        assert_eq!(total(&db, "needle"), 1);
        let rows = db
            .rows(
                "SELECT content,indexed_content,indexed_complete FROM search_content WHERE entry_id=?1",
                [small.id.as_str()],
            )
            .unwrap();
        assert_eq!(text(&rows[0], 0).unwrap(), "alpha");
        assert_eq!(text(&rows[0], 1).unwrap(), "alpha");
        assert_eq!(integer(&rows[0], 2).unwrap(), 1);
        // The FTS index must reflect the rewritten documents too.
        assert_eq!(
            db.rows(
                "SELECT entry_id FROM search_content WHERE fts_match(indexed_content,'pla')",
                ()
            )
            .unwrap()
            .len(),
            0
        );
        db.shutdown().unwrap();
    }
    #[test]
    fn constraints_and_index_plans_are_enforced_by_real_engine() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let mut db = Database::open(&path).unwrap();
        assert!(
            db.exec("UPDATE effective_policy SET max_entry_bytes=67108865", ())
                .is_err()
        );
        assert!(
            db.exec("INSERT INTO payloads VALUES('missing',x'00')", ())
                .is_err()
        );
        let plan = db
            .rows(
                "EXPLAIN QUERY PLAN SELECT id FROM entries ORDER BY recency DESC,id LIMIT 10",
                (),
            )
            .unwrap();
        assert!(
            plan.iter()
                .any(|r| text(r, 3).unwrap().contains("entries_order"))
        );
        assert!(browse_uses_favorite_order(&db));
        let plan=db.rows("EXPLAIN QUERY PLAN SELECT entry_id FROM search_content WHERE fts_match(indexed_content,'uni')",()).unwrap();
        let details = plan.iter().map(|r| text(r, 3).unwrap()).collect::<Vec<_>>();
        assert!(
            details.iter().any(|p| p.contains("QUERY INDEX METHOD fts")),
            "{details:?}"
        );
        db.shutdown().unwrap();
    }
}
