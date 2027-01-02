use super::{
    ArtifactRecord, InlineEchoRecord, StorePolicy, Unfinished,
    contents::{Contents, same},
    engine::{Engine, in_range, integer, sql_int, text, unreadable, unsigned},
    files::{
        Owner, SIDECARS, directory, exists_unfollowed, open_private, protect_sidecars,
        secure_directory, sidecar, sync_directory,
    },
    panics,
    prepared::{Body, Prepared},
    replacement, upgrade,
};
use crate::{
    backend::{
        BackendError, BackendErrorKind, BackendResult, EntryTarget, invalid_data, operation_error,
    },
    model::{EntrySummary, HistoryPage, HistoryQuery, kind_from_label},
};
use std::{
    borrow::Cow,
    collections::{HashSet, VecDeque},
    ffi::OsString,
    fs::{self, File},
    os::unix::ffi::OsStringExt as _,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use turso::{IntoParams, Row, params};

const COLUMNS: &str = "e.id,e.revision,e.kind,e.resolved_mime,e.byte_size,e.favorite,e.preview";
const ARTIFACT_COLUMNS: &str =
    "a.path,a.source_entry_id,a.image_identity,a.created_at,a.device,a.inode,a.owner";
const CONTENTS: &str = "-contents";
/// What [`reset`] puts behind the name of the database, before the time.
const ASIDE: &str = ".reset-";
/// Not in any order: asked for one, the engine reads the whole history in that order
/// instead of using the index of the digests.
const ALIKE: &str =
    "SELECT n,id,file,recency FROM entries WHERE digest=?1 AND mime=?2 AND byte_size=?3";
/// A search takes the storage thread for this much at a time.
const TEXT_BYTES: u64 = 1024 * 1024;
const TEXT_TIME: Duration = Duration::from_millis(8);

/// What the history holds, kept along so that no write has to count.
#[derive(Clone, Copy, Default)]
struct Held {
    regular: u64,
    favorites: u64,
    bytes: u64,
}
impl Held {
    fn of(&mut self, favorite: bool) -> &mut u64 {
        if favorite {
            &mut self.favorites
        } else {
            &mut self.regular
        }
    }
}

pub(super) struct Database {
    /// `None` only after a failure to open the file again, which also blocks.
    engine: Option<Engine>,
    /// Set once the store is open.
    _owner: Option<Owner>,
    path: PathBuf,
    contents: Contents,
    /// Why nothing may be read or written any more, until the next start.
    pub(super) blocked: Option<String>,
    /// The entry last put on the clipboard (captured, or restored by us); not
    /// merely the newest row. A deleted current entry leaves nothing current.
    /// Seeded from the newest row at open, since the clipboard outlives restarts.
    current: Option<String>,
    held: Held,
    /// Content files whose rows the running transaction deletes, and those that
    /// could not be removed after an earlier one.
    doomed: Vec<String>,
}

/// The content of an entry, as the storage thread hands it over.
pub(super) enum Content {
    Bytes(Vec<u8>),
    /// Open, so that a deletion meanwhile takes nothing away.
    File(File),
}

/// An entry as a search passes it.
pub(super) struct Passed {
    pub n: i64,
    pub revision: u64,
    pub recency: i64,
    pub searchable: bool,
    pub size: u64,
    pub file: Option<String>,
}

impl Database {
    /// Open the history, or begin one where there is none. What is damaged is refused, and
    /// left as it is: only the person decides what becomes of it.
    pub(super) fn open(path: &Path) -> BackendResult<Self> {
        secure_directory(path)?;
        let owner = Owner::acquire(path)?;
        let (contents, log) = (sidecar(path, CONTENTS), sidecar(path, "-wal"));
        let had_contents = exists_unfollowed(&contents)?;
        let had_log = exists_unfollowed(&log)?;
        // The engine may panic over a damaged file.
        let opened = catch_unwind(AssertUnwindSafe(|| Self::open_owned(path)));
        match opened.unwrap_or_else(|panic| {
            Err(unreadable(&format!(
                "the storage engine gave up on it ({})",
                panics::said(&*panic)
            )))
        }) {
            Ok(db) => Ok(Self {
                _owner: Some(owner),
                ..db
            }),
            Err(error) => {
                // Nothing that was only begun is left, or every start would leave some more.
                if let Err(error) = replacement::begin(path) {
                    tracing::warn!(%error, "Files of a clipboard history that was not finished are left");
                }
                if !had_contents {
                    let _ = fs::remove_dir(&contents);
                }
                // The engine makes an empty one just by looking.
                if !had_log && length_of(&log).is_ok_and(|it| it == Some(0)) {
                    let _ = fs::remove_file(&log);
                }
                Err(match error.kind {
                    BackendErrorKind::InvalidData => BackendError::damaged(error.to_string()),
                    _ => error,
                })
            }
        }
    }
    fn open_owned(path: &Path) -> BackendResult<Self> {
        if let Err(error) = finish(path)? {
            tracing::warn!(%error, "A wiped clipboard history is not gone completely");
        }
        replacement::begin(path)?;
        // From the files alone: an engine throws away the log of an empty file. A new history
        // gets its name only when it is whole, so an empty one never is a new one.
        let length = length_of(path)?;
        if length.unwrap_or(0) == 0 {
            if has_parts(path)? {
                let what = if length.is_some() { "empty" } else { "gone" };
                return Err(BackendError::damaged(format!(
                    "The history database is {what}, but its log or its contents are there"
                )));
            }
            protect_sidecars(path)?;
            Engine::create(&replacement::begin(path)?)?.close()?;
            replacement::decide(path, replacement::READY)?;
            replacement::finish(path)?;
        }
        let (file, _) = open_private(path)?;
        protect_sidecars(path)?;
        let engine = match Engine::connect(path, file) {
            Ok(engine) => engine,
            // Yesterday's history names an index that this engine does not know.
            Err(refused) => {
                let old = upgrade::Old::open(path).map_err(|error| match error.kind {
                    BackendErrorKind::InvalidData => refused,
                    _ => error,
                })?;
                old.take_over(path, &Contents::open(sidecar(path, CONTENTS))?)?;
                Engine::connect(path, open_private(path)?.0)?
            }
        };
        // Check identity before executing any schema or policy mutations.
        engine.identify()?;
        engine.require_durability()?;
        engine.validate_schema()?;
        let mut db = Self {
            engine: Some(engine),
            _owner: None,
            path: path.to_owned(),
            contents: Contents::open(sidecar(path, CONTENTS))?,
            blocked: None,
            current: None,
            held: Held::default(),
            doomed: Vec::new(),
        };
        db.count()?;
        // Admission is a live readiness/privacy decision, never restored on restart.
        db.write("UPDATE effective_policy SET admission=0 WHERE id=1", ())?;
        db.match_files()?;
        db.current = db.newest()?;
        // A history that has lost its limits is whole all the same. So is one that has others
        // than a history can have: nothing could be recorded or set with these. It gets the
        // default ones, which remove nothing before something new comes.
        match db.policy().and_then(|policy| policy.check()) {
            Err(error) if error.kind == BackendErrorKind::InvalidData => {
                tracing::warn!(%error, "The clipboard history gets the default limits");
                db.transaction(|db| {
                    db.exec("DELETE FROM effective_policy", ())?;
                    db.exec("INSERT INTO effective_policy VALUES(1,0,1,1,1,1,1)", ())?;
                    db.set_policy(&StorePolicy::default())
                })?;
            }
            checked => checked?,
        }
        db.revision()?;

        protect_sidecars(path)?;
        Ok(db)
    }
    /// Do one piece of work. If the engine panics over it, nobody knows what it left behind,
    /// so that was the last one before the next start.
    pub(super) fn run<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> BackendResult<T>,
    ) -> BackendResult<T> {
        self.ensure_open()?;
        catch_unwind(AssertUnwindSafe(|| work(self))).unwrap_or_else(|panic| {
            let said = panics::said(&*panic);
            tracing::error!(%said, "The clipboard history is closed until the next start");
            Err(self.fence(&format!(
                "The storage engine gave up; restart required: {said}"
            )))
        })
    }
    fn ensure_open(&self) -> BackendResult<()> {
        match &self.blocked {
            Some(why) => Err(BackendError::uncertain(format!(
                "History storage is fenced. {why}"
            ))),
            None => Ok(()),
        }
    }
    fn fence(&mut self, why: &str) -> BackendError {
        self.blocked = Some(why.to_owned());
        BackendError::uncertain(why)
    }
    /// The files of the contents, for writing new ones outside the storage thread.
    pub(super) fn contents(&self) -> Contents {
        self.contents.clone()
    }
    fn count(&mut self) -> BackendResult<()> {
        let mut held = Held::default();
        for row in self.rows(
            "SELECT favorite,count(*),coalesce(sum(byte_size),0) FROM entries GROUP BY favorite",
            (),
        )? {
            *held.of(integer(&row, 0)? != 0) = unsigned(&row, 1)?;
            held.bytes += unsigned::<u64>(&row, 2)?;
        }
        self.held = held;
        Ok(())
    }
    /// Remove the content files without an entry, which a crash leaves. An entry whose file
    /// is missing or was cut short stays, and so does what is left of the file: it cannot be
    /// used, but it is not for us to delete.
    fn match_files(&mut self) -> BackendResult<()> {
        let mut named = HashSet::new();
        let mut lost = 0;
        for row in self.rows(
            "SELECT file,byte_size FROM entries WHERE file IS NOT NULL",
            (),
        )? {
            let (file, size) = (text(&row, 0)?, unsigned(&row, 1)?);
            lost += usize::from(self.contents.read(&file, size).is_err());
            named.insert(file);
        }
        if lost > 0 {
            tracing::warn!(
                entries = lost,
                "Clipboard entries have lost their content file and cannot be used"
            );
        }
        let left = self.contents.sweep(&named)?;
        if left > 0 {
            tracing::info!(
                files = left,
                "Clipboard content files without an entry removed"
            );
        }
        Ok(())
    }
    fn engine(&self) -> BackendResult<&Engine> {
        let engine = self.engine.as_ref();
        engine.ok_or_else(|| BackendError::unavailable("History database is closed"))
    }
    fn exec(&self, sql: &str, params: impl IntoParams) -> BackendResult<u64> {
        self.engine()?.exec(sql, params)
    }
    fn rows(&self, sql: &str, params: impl IntoParams) -> BackendResult<Vec<Row>> {
        self.engine()?.rows(sql, params)
    }
    fn scalar(&self, sql: &str, params: impl IntoParams) -> BackendResult<i64> {
        self.engine()?.scalar(sql, params)
    }
    fn transaction<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> BackendResult<T>,
    ) -> BackendResult<T> {
        self.ensure_open()?;
        // A failed BEGIN opened nothing, so its error is a definite non-commit.
        self.exec("BEGIN IMMEDIATE", ())?;
        let (held, doomed) = (self.held, self.doomed.len());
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
        if result.is_err() || settled.is_err() {
            self.held = held;
            self.doomed.truncate(doomed);
        }
        if let Err(message) = settled {
            return Err(self.fence(message));
        }
        // Only now: until the commit, a file still had its row.
        if let Err(error) = self.remove_doomed() {
            tracing::warn!(%error, "A clipboard content file could not be removed yet");
        }
        result
    }
    /// Remove the content files whose rows are gone, also those where this failed before. It
    /// was tried at the commit already, so this is to know whether any is left.
    pub(super) fn remove_doomed(&mut self) -> BackendResult<()> {
        self.contents.remove(&self.doomed)?;
        self.doomed.clear();
        Ok(())
    }
    /// One statement in its own transaction.
    pub(super) fn write(&mut self, sql: &str, params: impl IntoParams) -> BackendResult<()> {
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
    pub(super) fn held(&self) -> (u64, u64) {
        (self.held.regular, self.held.favorites)
    }
    pub(super) fn policy(&self) -> BackendResult<StorePolicy> {
        let rows=self.rows("SELECT admission,max_entries,max_favorites,max_entry_bytes,max_total_bytes,collapse_self_echoes FROM effective_policy WHERE id=1",())?;
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Missing history policy"))?;
        Ok(StorePolicy {
            admission: integer(row, 0)? != 0,
            max_entries: unsigned(row, 1)?,
            max_favorites: unsigned(row, 2)?,
            max_entry_bytes: unsigned(row, 3)?,
            max_total_bytes: unsigned(row, 4)?,
            collapse_self_echoes: integer(row, 5)? != 0,
        })
    }
    pub(super) fn apply_policy(&mut self, policy: StorePolicy) -> BackendResult<u64> {
        policy.check()?;
        let held = |db: &Self| db.held.regular + db.held.favorites;
        let all = held(self);
        self.transaction(|db| {
            let before = db.policy()?;
            if before == policy {
                return Ok(());
            }
            db.set_policy(&policy)?;
            if policy.max_entry_bytes < before.max_entry_bytes {
                db.delete("byte_size>?1", [sql_int(policy.max_entry_bytes)])?;
            }
            if !policy.same_limits(&before) {
                db.retain(&policy, None)?;
            }
            db.bump().map(drop)
        })?;
        Ok(all.saturating_sub(held(self)))
    }
    fn set_policy(&self, policy: &StorePolicy) -> BackendResult<()> {
        self.engine()?.set_policy(policy)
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
    /// An entry, its captured MIME type, and its content or at least the first
    /// `prefix` bytes of it.
    pub(super) fn get(
        &self,
        id: &str,
        expected: Option<u64>,
        prefix: Option<usize>,
    ) -> BackendResult<(EntrySummary, String, Content)> {
        let summary = self.summary(id, expected)?;
        let rows = self.rows("SELECT n,mime,file FROM entries WHERE id=?1", [id])?;
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Clipboard payload is missing"))?;
        let content = match optional(row, 2)? {
            Some(file) => Content::File(self.contents.read(&file, summary.byte_size)?),
            None => Content::Bytes(self.inline(integer(row, 0)?, summary.byte_size, prefix)?),
        };
        Ok((summary, text(row, 1)?, content))
    }
    /// The content of an entry that has no file, or the first bytes of it.
    pub(super) fn inline(
        &self,
        n: i64,
        size: u64,
        prefix: Option<usize>,
    ) -> BackendResult<Vec<u8>> {
        let (rows, length) = match prefix {
            None => (
                self.rows("SELECT bytes FROM payloads WHERE n=?1", [n])?,
                size,
            ),
            Some(most) => (
                self.rows(
                    "SELECT substr(bytes,1,?2) FROM payloads WHERE n=?1",
                    params![n, sql_int(most)],
                )?,
                size.min(most as u64),
            ),
        };
        let row = rows
            .first()
            .ok_or_else(|| invalid_data("Clipboard payload is missing"))?;
        let bytes = row.get::<Vec<u8>>(0).map_err(operation_error)?;
        if bytes.len() as u64 != length {
            return Err(invalid_data("Clipboard payload length mismatch"));
        }
        Ok(bytes)
    }
    /// A page of the whole history. Reads neither contents nor the text of them.
    pub(super) fn browse(&self, query: &HistoryQuery) -> BackendResult<HistoryPage> {
        let collapse = query.collapse_self_echoes;
        let limit = query.limit.min(crate::backend::MAX_QUERY_LIMIT);
        let mut entries = self
            .rows(
                &format!("SELECT {COLUMNS} FROM entries e WHERE (?1=0 OR e.echo_source_id IS NULL) ORDER BY e.favorite DESC,e.recency DESC LIMIT ?2 OFFSET ?3"),
                params![i64::from(collapse), sql_int(limit + 1), sql_int(query.offset)],
            )?
            .iter()
            .map(decode_summary)
            .collect::<BackendResult<Vec<_>>>()?;
        let has_more = entries.len() > limit;
        entries.truncate(limit);
        let current = self.mark_current(&mut entries, collapse)?;
        Ok(HistoryPage {
            revision: self.revision()?,
            total: self.shown(collapse)?,
            generation: query.generation,
            current,
            next_offset: (has_more && limit > 0)
                .then(|| query.offset.checked_add(entries.len()))
                .flatten(),
            entries,
            has_more,
        })
    }
    /// How many entries the history shows, with or without its own echoes.
    pub(super) fn shown(&self, collapse_self_echoes: bool) -> BackendResult<usize> {
        let all = self.held.regular + self.held.favorites;
        let hidden: u64 = if collapse_self_echoes {
            in_range(self.scalar("SELECT count(*) FROM entries WHERE echo_source_id>''", ())?)?
        } else {
            0
        };
        Ok(usize::try_from(all.saturating_sub(hidden)).unwrap_or(usize::MAX))
    }
    /// The entries a search passes next, in the order of a page: after the one of
    /// `recency`, or from the newest.
    pub(super) fn pass(
        &self,
        favorite: bool,
        recency: i64,
        collapse_self_echoes: bool,
        limit: usize,
    ) -> BackendResult<Vec<Passed>> {
        self.rows(
            "SELECT n,revision,recency,searchable,byte_size,file FROM entries WHERE favorite=?1 AND recency<?2 AND (?3=0 OR echo_source_id IS NULL) ORDER BY recency DESC LIMIT ?4",
            params![i64::from(favorite), recency, i64::from(collapse_self_echoes), sql_int(limit)],
        )?
        .iter()
        .map(|row| {
            Ok(Passed {
                n: integer(row, 0)?,
                revision: unsigned(row, 1)?,
                recency: integer(row, 2)?,
                searchable: integer(row, 3)? != 0,
                size: unsigned(row, 4)?,
                file: optional(row, 5)?,
            })
        })
        .collect()
    }
    /// Contents to search, in this order: as many as do not keep others waiting.
    pub(super) fn texts(&self, wanted: &[(i64, u64)]) -> BackendResult<VecDeque<Vec<u8>>> {
        let started = Instant::now();
        let mut texts = VecDeque::new();
        let mut bytes = 0;
        for (n, size) in wanted {
            texts.push_back(self.inline(*n, *size, None)?);
            bytes += size;
            if bytes >= TEXT_BYTES || started.elapsed() >= TEXT_TIME {
                break;
            }
        }
        Ok(texts)
    }
    /// The entries a search has found, and the current one.
    pub(super) fn found(
        &self,
        found: &[i64],
        collapse_self_echoes: bool,
    ) -> BackendResult<(Vec<EntrySummary>, Option<EntrySummary>)> {
        let mut entries = Vec::with_capacity(found.len());
        for n in found {
            let rows = self.rows(
                &format!("SELECT {COLUMNS} FROM entries e WHERE e.n=?1"),
                [*n],
            )?;
            let row = rows.first();
            entries.push(decode_summary(row.ok_or_else(|| {
                invalid_data("A found clipboard entry is missing")
            })?)?);
        }
        let current = self.mark_current(&mut entries, collapse_self_echoes)?;
        Ok((entries, current))
    }
    fn mark_current(
        &self,
        entries: &mut [EntrySummary],
        collapse_self_echoes: bool,
    ) -> BackendResult<Option<EntrySummary>> {
        let current = self.current_summary(collapse_self_echoes)?;
        for entry in entries {
            entry.current = current
                .as_ref()
                .is_some_and(|current| current.id == entry.id);
        }
        Ok(current)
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
    /// The policy, if it takes a new content of this size.
    fn admitting(&self, size: usize) -> BackendResult<StorePolicy> {
        let policy = self.policy()?;
        if !policy.admission {
            return Err(BackendError::unavailable(
                "Clipboard history admission is closed",
            ));
        }
        allowed_size(&policy, size)?;
        Ok(policy)
    }
    /// Before a large content is written to a file: is it wanted, and is it here already?
    /// If one has the same digest, the caller compares the bytes.
    pub(super) fn expect(&self, new: &Prepared) -> BackendResult<Option<(String, File)>> {
        let policy = self.admitting(new.size)?;
        let known = self.alike(new)?.into_iter().next();
        if known.is_none() && policy.max_entries == 0 {
            return Err(no_capacity());
        }
        // An entry that has lost its content is not known to be the same.
        Ok(known.and_then(|(_, id, file)| {
            let file = self.contents.read(&file?, new.size as u64);
            Some((id, file.ok()?))
        }))
    }
    /// The content was found to be that of the entry `id`. `None` if that has changed.
    pub(super) fn observe(
        &mut self,
        id: &str,
        new: &Prepared,
    ) -> BackendResult<Option<EntrySummary>> {
        let observed = self.transaction(|db| {
            let policy = db.admitting(new.size)?;
            if !db.alike(new)?.iter().any(|(_, known, _)| known == id) {
                return Ok(None);
            }
            db.observe_again(id, &policy).map(Some)
        })?;
        Ok(observed.map(|summary| self.now_current(summary)))
    }
    pub(super) fn insert(&mut self, new: &Prepared, body: Body) -> BackendResult<EntrySummary> {
        let result = self.transaction(|db| db.insert_locked(new, &body));
        // After an uncertain commit a row may name the file. The next start will know.
        let named = match &result {
            Ok((_, stored)) => *stored,
            Err(error) => error.is_uncertain(),
        };
        if let Body::File(file) = body
            && named
        {
            file.keep();
        }
        // Only capture and our own publication insert, so this is now on the clipboard.
        result.map(|(summary, _)| self.now_current(summary))
    }
    fn now_current(&mut self, mut summary: EntrySummary) -> EntrySummary {
        self.current = Some(summary.id.clone());
        summary.current = true;
        summary
    }
    /// Entries with the digest, type and size of `new`, newest first. The bytes decide.
    fn alike(&self, new: &Prepared) -> BackendResult<Vec<(i64, String, Option<String>)>> {
        let mut alike = self
            .rows(
                ALIKE,
                params![new.digest.as_slice(), new.mime.as_str(), sql_int(new.size)],
            )?
            .iter()
            .map(|row| {
                let entry = (integer(row, 0)?, text(row, 1)?, optional(row, 2)?);
                Ok((integer(row, 3)?, entry))
            })
            .collect::<BackendResult<Vec<_>>>()?;
        alike.sort_unstable_by_key(|(recency, _)| std::cmp::Reverse(*recency));
        Ok(alike.into_iter().map(|(_, entry)| entry).collect())
    }
    fn duplicate(&self, new: &Prepared, body: &Body) -> BackendResult<Option<String>> {
        for (n, id, file) in self.alike(new)? {
            let equal = match (body, file) {
                (Body::Row(bytes), None) => {
                    self.scalar(
                        "SELECT count(*) FROM payloads WHERE n=?1 AND bytes=?2",
                        params![n, bytes.as_slice()],
                    )? == 1
                }
                (Body::File(pending), Some(file)) => {
                    match self.contents.read(&file, new.size as u64) {
                        Ok(file) => same(file, pending.read(new.size as u64)?)?,
                        // It has lost its content, so this is a new entry.
                        Err(_) => false,
                    }
                }
                _ => false,
            };
            if equal {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }
    /// The entry, and whether it is a new one.
    fn insert_locked(
        &mut self,
        new: &Prepared,
        body: &Body,
    ) -> BackendResult<(EntrySummary, bool)> {
        let policy = self.admitting(new.size)?;
        if let Some(id) = self.duplicate(new, body)? {
            return Ok((self.observe_again(&id, &policy)?, false));
        }
        if policy.max_entries == 0 {
            return Err(no_capacity());
        }
        let revision = sql_int(self.bump()?);
        let recency = self.sequence()?;
        let id = format!("entry-{}", uuid::Uuid::new_v4());
        self.exec("INSERT INTO entries(id,revision,favorite,recency,mime,byte_size,digest,preview,kind,resolved_mime,searchable) VALUES(?1,?2,0,?3,?4,?5,?6,?7,?8,?9,?10)", params![id.as_str(), revision, recency, new.mime.as_str(), sql_int(new.size), new.digest.as_slice(), new.preview.as_str(), new.kind, new.resolved_mime.as_str(), i64::from(new.searchable)])?;
        self.write_content(&id, new, body)?;
        self.held.regular += 1;
        self.held.bytes += new.size as u64;
        self.retain(&policy, Some(&id))?;
        Ok((self.summary(&id, None)?, true))
    }
    /// The content of an existing entry was captured or published again.
    fn observe_again(&mut self, id: &str, policy: &StorePolicy) -> BackendResult<EntrySummary> {
        let existing = self.summary(id, None)?;
        // Re-observing the already-current exact bytes changes nothing.
        // In particular an explicit copy must not invalidate its own
        // revision merely because our capture worker sees publication.
        if existing.current && self.newest()?.as_deref() == Some(id) {
            return Ok(existing);
        }
        let revision = sql_int(self.bump()?);
        let recency = self.sequence()?;
        self.exec(
            "UPDATE entries SET revision=?1,recency=?2 WHERE id=?3",
            params![revision, recency, id],
        )?;
        self.retain(policy, Some(id))?;
        self.summary(id, None)
    }
    fn newest(&self) -> BackendResult<Option<String>> {
        self.rows("SELECT id FROM entries ORDER BY recency DESC LIMIT 1", ())?
            .first()
            .map(|row| text(row, 0))
            .transpose()
    }
    /// Record that an existing entry was put back on the clipboard: it becomes
    /// current and newest. Its own revision is unchanged, so a client still
    /// holding it (e.g. after an edit) is not made stale by the copy.
    pub(super) fn promote(&mut self, id: &str) -> BackendResult<()> {
        if self.current.as_deref() == Some(id) && self.newest()?.as_deref() == Some(id) {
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
    /// The content of the entry `id`, which must have none.
    fn write_content(&self, id: &str, new: &Prepared, body: &Body) -> BackendResult<()> {
        match body {
            Body::Row(bytes) => self.exec(
                "INSERT INTO payloads(n,bytes) SELECT n,?2 FROM entries WHERE id=?1",
                params![id, bytes.as_slice()],
            )?,
            Body::File(file) => self.exec(
                "UPDATE entries SET file=?2 WHERE id=?1",
                params![id, file.name()],
            )?,
        };
        for path in &new.paths {
            self.exec(
                "INSERT INTO entry_artifacts(entry_id,path) VALUES(?1,?2)",
                params![id, path.as_str()],
            )?;
        }
        if let Some(source) = self.echo_source(id, new)? {
            self.exec(
                "UPDATE entries SET echo_source_id=?1 WHERE id=?2",
                params![source, id],
            )?;
        }
        Ok(())
    }
    /// A URI echo is hidden only after checking registered file ownership and
    /// exact image identity; arbitrary user paths never become echo aliases.
    fn echo_source(&self, id: &str, new: &Prepared) -> BackendResult<Option<String>> {
        let Some(source) = &new.local_image else {
            return Ok(None);
        };
        let Some(record) = self.artifact_get(&path_text(&source.path)?)? else {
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
    /// Whether the entry can take a content of this size, before that is written.
    pub(super) fn replaceable(&self, id: &str, expected: u64, size: usize) -> BackendResult<()> {
        self.summary(id, Some(expected))?;
        allowed_size(&self.policy()?, size)
    }
    pub(super) fn replace(
        &mut self,
        id: &str,
        expected: u64,
        new: &Prepared,
        body: Body,
    ) -> BackendResult<EntrySummary> {
        let result = self.transaction(|db| {
            let old = db.summary(id, Some(expected))?;
            let policy = db.policy()?;
            allowed_size(&policy, new.size)?;
            let revision = db.bump()?;
            for row in db.rows("SELECT file FROM entries WHERE id=?1 AND file IS NOT NULL", [id])? {
                db.doomed.push(text(&row, 0)?);
            }
            db.exec("DELETE FROM payloads WHERE n=(SELECT n FROM entries WHERE id=?1)", [id])?;
            db.exec("DELETE FROM entry_artifacts WHERE entry_id=?1", [id])?;
            db.exec("UPDATE entries SET revision=?1,mime=?2,byte_size=?3,digest=?4,preview=?5,kind=?6,resolved_mime=?7,searchable=?8,file=NULL,echo_source_id=NULL WHERE id=?9", params![sql_int(revision), new.mime.as_str(), sql_int(new.size), new.digest.as_slice(), new.preview.as_str(), new.kind, new.resolved_mime.as_str(), i64::from(new.searchable), id])?;
            db.exec("UPDATE entries SET echo_source_id=NULL WHERE echo_source_id=?1", [id])?;
            // An image made from the content before is nobody's now, and is cleaned up.
            db.exec("UPDATE artifacts SET source_entry_id='' WHERE source_entry_id=?1", [id])?;
            db.write_content(id, new, &body)?;
            db.held.bytes = db.held.bytes - old.byte_size + new.size as u64;
            db.retain(&policy, Some(id))?;
            db.summary(id, None)
        });
        if let Body::File(file) = body
            && result
                .as_ref()
                .map_or_else(BackendError::is_uncertain, |_| true)
        {
            file.keep();
        }
        result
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
            *db.held.of(!value) -= 1;
            *db.held.of(value) += 1;
            db.retain(&policy, Some(id))
        })
    }
    /// Delete entries at the user's wish.
    pub(super) fn remove_many(&mut self, targets: &[EntryTarget]) -> BackendResult<()> {
        if targets.is_empty() {
            return Ok(());
        }
        self.transaction(|db| {
            let mut numbers = std::collections::BTreeSet::new();
            let mut stale = false;
            for target in targets {
                let rows = db.rows(
                    "SELECT n,revision FROM entries WHERE id=?1",
                    [target.opaque_id.as_str()],
                )?;
                let row = rows
                    .first()
                    .ok_or_else(|| BackendError::not_found("Clipboard entry does not exist"))?;
                stale |= unsigned::<u64>(row, 1)? != target.expected_revision;
                numbers.insert(integer(row, 0)?);
            }
            if stale {
                return Err(BackendError::stale("Clipboard entry revision changed"));
            }
            for n in numbers {
                db.delete("n=?1", [n])?;
            }
            db.bump().map(drop)
        })
    }
    /// Delete everything but the policy, the revision and the records of generated files,
    /// also what [`reset`] has moved aside. Returns what is left all the same. After an error
    /// nothing is wiped, unless that is uncertain.
    ///
    /// The history is not emptied but replaced by a new file, which takes as long for a
    /// hundred thousand entries as for one, and leaves no freed pages. Once the
    /// replacement is decided, a crash cannot keep it from being finished.
    pub(super) fn wipe(&mut self) -> BackendResult<Vec<String>> {
        self.ensure_open()?;
        let decided = self
            .prepare_wipe()
            .and_then(|()| replacement::decide(&self.path, replacement::WIPED));
        if let Err(error) = decided {
            if error.is_uncertain() {
                return Err(self.fence(&format!(
                    "The history is perhaps wiped; restart required: {error}"
                )));
            }
            if let Err(error) = replacement::begin(&self.path) {
                tracing::warn!(%error, "Files of a wipe that did not happen are left");
            }
            return Err(error);
        }
        // From here on the history is wiped, whatever else fails.
        self.engine = None;
        let aside = finish(&self.path).map_err(|error| {
            self.fence(&format!(
                "The history is wiped, but not yet completely; restart required: {error}"
            ))
        })?;
        self.held = Held::default();
        self.current = None;
        self.doomed.clear();
        let swept = self.contents.sweep(&HashSet::new()).map(drop);
        match Engine::reopen(&self.path) {
            Ok(engine) => self.engine = Some(engine),
            Err(error) => {
                return Err(self.fence(&format!(
                    "The history is wiped, but the new one cannot be opened; restart required: {error}"
                )));
            }
        }
        let left = [aside, swept].into_iter().filter_map(Result::err);
        Ok(left
            .map(|error| format!("A file with contents of the history is left: {error}"))
            .collect())
    }
    pub(super) fn unfinished(&self) -> BackendResult<Option<Unfinished>> {
        replacement::unfinished(&self.path)
    }
    pub(super) fn set_unfinished(&self, left: Option<Unfinished>) -> BackendResult<()> {
        replacement::set_unfinished(&self.path, left)
    }
    /// The file that a wipe puts in the place of the history, closed.
    fn prepare_wipe(&self) -> BackendResult<()> {
        let engine = Engine::create(&replacement::begin(&self.path)?)?;
        engine.set_policy(&self.policy()?)?;
        for record in self.artifacts()? {
            engine.put_artifact(&record)?;
        }
        engine.exec(
            "UPDATE store_meta SET revision=?1,sequence=?2 WHERE id=1",
            params![
                sql_int(self.revision()?.saturating_add(1)),
                self.scalar("SELECT sequence FROM store_meta WHERE id=1", ())?
            ],
        )?;
        engine.close()
    }
    /// Delete the entries that `which` selects, and doom their files. Row by row: for a
    /// list or a subquery the engine reads the whole table.
    fn delete(&mut self, which: &str, params: impl IntoParams) -> BackendResult<()> {
        let rows = self.rows(
            &format!("SELECT n,favorite,byte_size,file FROM entries WHERE {which}"),
            params,
        )?;
        if rows.is_empty() {
            return Ok(());
        }
        for row in &rows {
            self.exec("DELETE FROM entries WHERE n=?1", [integer(row, 0)?])?;
            *self.held.of(integer(row, 1)? != 0) -= 1;
            self.held.bytes -= unsigned::<u64>(row, 2)?;
            self.doomed.extend(optional(row, 3)?);
        }
        Ok(())
    }
    // Favorites and the others have limits of their own, and both share the bytes, for
    // which favorites go last. The oldest go first. The mutation target is protected, or
    // the transaction fails rather than losing its result.
    fn retain(&mut self, policy: &StorePolicy, protected: Option<&str>) -> BackendResult<()> {
        let protected = protected.unwrap_or("");
        for (favorite, limit) in [(false, policy.max_entries), (true, policy.max_favorites)] {
            let excess = self.held.of(favorite).saturating_sub(u64::from(limit));
            if excess > 0 {
                self.delete(
                    "favorite=?1 AND id<>?2 ORDER BY recency LIMIT ?3",
                    params![i64::from(favorite), protected, sql_int(excess)],
                )?;
            }
            if *self.held.of(favorite) > u64::from(limit) {
                return Err(no_capacity());
            }
        }
        for favorite in [false, true] {
            while self.held.bytes > policy.max_total_bytes {
                let mut excess = self.held.bytes - policy.max_total_bytes;
                let mut last = None;
                for row in self.rows(
                    "SELECT recency,byte_size FROM entries WHERE favorite=?1 AND id<>?2 ORDER BY recency LIMIT 500",
                    params![i64::from(favorite), protected],
                )? {
                    last = Some(integer(&row, 0)?);
                    let size = unsigned::<u64>(&row, 1)?;
                    if size >= excess {
                        break;
                    }
                    excess -= size;
                }
                let Some(last) = last else { break };
                self.delete(
                    "favorite=?1 AND id<>?2 AND recency<=?3",
                    params![i64::from(favorite), protected, last],
                )?;
            }
        }
        if self.held.bytes > policy.max_total_bytes {
            return Err(no_capacity());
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
        let path = path_text(&record.path)?;
        let path = path.as_ref();
        if !record.path.is_absolute()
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
            if db.scalar("SELECT count(*) FROM artifacts", ())? >= 4096
                && db.scalar("SELECT count(*) FROM artifacts WHERE path=?1", [path])? == 0
            {
                return Err(invalid_data("Artifact registry is full"));
            }
            db.engine()?.put_artifact(&record)
        })
    }
    pub(super) fn forget_artifact(&mut self, path: &Path) -> BackendResult<()> {
        self.write(
            "DELETE FROM artifacts WHERE path=?1",
            [path_text(path)?.as_ref()],
        )
    }
    pub(super) fn artifact_references(&self) -> BackendResult<HashSet<PathBuf>> {
        self.rows("SELECT a.path FROM artifacts a WHERE EXISTS (SELECT 1 FROM entries e WHERE e.id=a.source_entry_id) OR EXISTS (SELECT 1 FROM entry_artifacts ea WHERE ea.path=a.path)",())?.iter().map(|r|text(r,0).map(path_of)).collect()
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
            db.engine()?.put_inline_echo(&record)?;
            db.exec("DELETE FROM inline_echoes WHERE image_identity IN (SELECT image_identity FROM inline_echoes ORDER BY created_at DESC,image_identity LIMIT -1 OFFSET 4096)",()).map(drop)
        })
    }
    pub(super) fn clear_inline_echoes(&mut self) -> BackendResult<()> {
        self.write("DELETE FROM inline_echoes", ())
    }
    pub(super) fn shutdown(&mut self) -> BackendResult<()> {
        if self.blocked.is_some() {
            return Err(BackendError::unavailable(
                "Fenced history storage cannot confirm clean shutdown",
            ));
        }
        self.write("UPDATE effective_policy SET admission=0 WHERE id=1", ())?;
        self.engine()?.checkpoint()?;
        protect_sidecars(&self.path)
    }
}

/// Rows that are written the same way into a new file.
impl Engine {
    pub(super) fn set_policy(&self, policy: &StorePolicy) -> BackendResult<()> {
        self.exec("UPDATE effective_policy SET admission=?1,max_entries=?2,max_favorites=?3,max_entry_bytes=?4,max_total_bytes=?5,collapse_self_echoes=?6 WHERE id=1",params![i64::from(policy.admission),i64::from(policy.max_entries),i64::from(policy.max_favorites),sql_int(policy.max_entry_bytes),sql_int(policy.max_total_bytes),i64::from(policy.collapse_self_echoes)]).map(drop)
    }
    pub(super) fn put_artifact(&self, record: &ArtifactRecord) -> BackendResult<()> {
        self.exec("INSERT INTO artifacts(path,source_entry_id,image_identity,created_at,device,inode,owner) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(path) DO UPDATE SET source_entry_id=excluded.source_entry_id,image_identity=excluded.image_identity,created_at=excluded.created_at,device=excluded.device,inode=excluded.inode,owner=excluded.owner",params![path_text(&record.path)?.as_ref(),record.source_entry_id.as_str(),record.image_identity.as_str(),sql_int(record.created_at),record.device.cast_signed(),record.inode.cast_signed(),i64::from(record.owner)]).map(drop)
    }
    pub(super) fn put_inline_echo(&self, record: &InlineEchoRecord) -> BackendResult<()> {
        self.exec("INSERT INTO inline_echoes(image_identity,source_entry_id,created_at) VALUES(?1,?2,?3) ON CONFLICT(image_identity) DO UPDATE SET source_entry_id=excluded.source_entry_id,created_at=excluded.created_at",params![record.image_identity.as_str(),record.source_entry_id.as_str(),sql_int(record.created_at)]).map(drop)
    }
}

fn allowed_size(policy: &StorePolicy, size: usize) -> BackendResult<()> {
    let most = policy.max_entry_bytes.min(policy.max_total_bytes);
    if size as u64 > most {
        return Err(BackendError::new(
            BackendErrorKind::TooLarge { most },
            "Clipboard entry exceeds effective storage limits",
        ));
    }
    Ok(())
}
fn no_capacity() -> BackendError {
    invalid_data("Clipboard history has no capacity for this entry")
}
/// A path as it is stored. One that is no text is stored as its address. That begins with
/// `file:`, and a path with `/`, so neither is taken for the other.
pub(super) fn path_text(path: &Path) -> BackendResult<Cow<'_, str>> {
    if let Some(text) = path.to_str() {
        return Ok(text.into());
    }
    let address = url::Url::from_file_path(path);
    let address = address.map_err(|()| invalid_data("Artifact path must be absolute"))?;
    Ok(String::from(address).into())
}
/// Inverse of [`path_text`]: every folder, every `..` and the name come back with each of their
/// bytes. Of a path that is no text, slashes that are doubled or at the end and a `.` are not
/// written, as they lead nowhere else. It is not read as an address, in which a `..` would not
/// be left.
fn path_of(text: String) -> PathBuf {
    let Some(written) = text.strip_prefix("file://") else {
        return text.into();
    };
    let path = percent_encoding::percent_decode_str(written).collect();
    OsString::from_vec(path).into()
}
fn valid_echo_metadata(image_identity: &str, source_entry_id: &str, created_at: u64) -> bool {
    image_identity.len() <= 256 && source_entry_id.len() <= 128 && i64::try_from(created_at).is_ok()
}
/// Move the store, its sidecars and its content files aside so the next open starts
/// fresh. Takes the owner lock first, so it refuses while a daemon owns the store.
/// Nothing is deleted: the moved files keep the old history for export or recovery, until
/// a wipe removes them too.
pub(super) fn reset(path: &Path) -> BackendResult<Option<PathBuf>> {
    if !path.parent().is_some_and(|parent| parent.is_dir()) {
        return Ok(None);
    }
    let _owner = Owner::acquire(path)?;
    // If that was a wipe and something is left of it, the next one tries again.
    let _ = finish(path)?;
    let exists = exists_unfollowed(path)?;
    if !exists && !has_parts(path)? {
        return Ok(None);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let backup = sidecar(path, &format!("{ASIDE}{stamp}"));
    if exists_unfollowed(&backup)? {
        return Err(BackendError::unavailable(
            "A reset backup already exists; retry",
        ));
    }
    // The main file last: after a crash midway it still opens, if not with everything.
    for suffix in SIDECARS.into_iter().chain([CONTENTS]) {
        let side = sidecar(path, suffix);
        if exists_unfollowed(&side)? {
            fs::rename(&side, sidecar(&backup, suffix)).map_err(operation_error)?;
        }
    }
    if exists {
        fs::rename(path, &backup).map_err(operation_error)?;
    }
    Ok(Some(backup))
}
/// Finish a replacement that was decided. If it was a wipe, what [`reset`] moved aside goes
/// first, so that no crash can leave that behind a finished wipe; whether it all went is the
/// inner result.
fn finish(path: &Path) -> BackendResult<BackendResult<()>> {
    let aside = if replacement::is_wipe(path)? {
        remove_aside(path)
    } else {
        Ok(())
    };
    replacement::finish(path)?;
    Ok(aside)
}
/// Whether there is a content file, whatever the database says.
fn has_contents(path: &Path) -> BackendResult<bool> {
    match fs::read_dir(sidecar(path, CONTENTS)) {
        Ok(mut files) => Ok(files.next().is_some()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(operation_error(error)),
    }
}
/// Whether there is anything of a history beside the database itself.
fn has_parts(path: &Path) -> BackendResult<bool> {
    let log = |suffix| length_of(&sidecar(path, suffix));
    Ok(log("-wal")?.is_some_and(|it| it > 0)
        || log("-journal")?.is_some_and(|it| it > 0)
        || has_contents(path)?)
}
/// How long the file is, if there is one. A link is not followed.
fn length_of(path: &Path) -> BackendResult<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(file) => Ok(Some(file.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(operation_error(error)),
    }
}
/// Remove everything that [`reset`] has ever moved aside. The first failure is reported, and
/// the others are removed all the same.
fn remove_aside(path: &Path) -> BackendResult<()> {
    let folder = directory(path)?;
    let database = path.file_name().unwrap_or_default().to_string_lossy();
    let is_aside = |name: &str| {
        let rest = name.strip_prefix(&*database)?.strip_prefix(ASIDE)?;
        let suffix = rest.trim_start_matches(|it: char| it.is_ascii_digit());
        let known = suffix.is_empty() || suffix == CONTENTS || SIDECARS.contains(&suffix);
        (known && suffix.len() < rest.len()).then_some(())
    };
    let mut result = Ok(());
    for entry in fs::read_dir(folder).map_err(operation_error)? {
        let entry = entry.map_err(operation_error)?;
        let name = entry.file_name();
        if name.to_str().and_then(is_aside).is_none() {
            continue;
        }
        // A link is removed itself, not what it leads to.
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => fs::remove_dir_all(entry.path()),
            _ => fs::remove_file(entry.path()),
        };
        result = result.and(removed.map_err(|error| {
            operation_error(format!(
                "{} was moved aside earlier: {error}",
                name.display()
            ))
        }));
    }
    result.and(sync_directory(folder))
}
/// A TEXT that may be NULL.
fn optional(row: &Row, index: usize) -> BackendResult<Option<String>> {
    row.get(index).map_err(operation_error)
}
fn decode_artifact(row: &Row) -> BackendResult<ArtifactRecord> {
    Ok(ArtifactRecord {
        path: path_of(text(row, 0)?),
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
mod tests {
    use super::*;

    #[test]
    fn a_path_is_read_back_as_it_was_stored() {
        use std::os::unix::ffi::OsStrExt as _;
        for path in [
            b"/made up/100% and \"#?.png".as_slice(),
            b"/made \xff up/100% and \"#?\n.png",
            b"/made up/../there/\xff.png",
            b"/made \xff up/../there.png",
            b"/../%2e%2e/\xff/.../..",
        ] {
            let path = Path::new(std::ffi::OsStr::from_bytes(path));
            let stored = path_text(path).unwrap().into_owned();
            assert_eq!(path_of(stored).as_os_str(), path.as_os_str());
        }
        // A text is stored as it is. Otherwise what leads nowhere else is left out.
        for (path, read) in [
            (
                b"/made up//there/./".as_slice(),
                b"/made up//there/./".as_slice(),
            ),
            (b"/made \xff up/there/", b"/made \xff up/there"),
            (b"//made \xff up///there", b"/made \xff up/there"),
            (b"/made \xff up/./there/.", b"/made \xff up/there"),
        ] {
            let path = Path::new(std::ffi::OsStr::from_bytes(path));
            let stored = path_text(path).unwrap().into_owned();
            let again = path_of(stored);
            assert_eq!(again.as_os_str().as_bytes(), read);
            assert_eq!(again, path);
        }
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
    fn insert(db: &mut Database, bytes: &[u8]) -> BackendResult<EntrySummary> {
        let new = Prepared::new("text/plain", bytes);
        let body = if new.is_large() {
            Body::File(db.contents().write(bytes)?)
        } else {
            Body::Row(bytes.to_vec())
        };
        db.insert(&new, body)
    }
    fn bytes(db: &Database, id: &str) -> Vec<u8> {
        match db.get(id, None, None).unwrap().2 {
            Content::Bytes(bytes) => bytes,
            Content::File(mut file) => {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
                bytes
            }
        }
    }
    fn files(db: &Database) -> usize {
        fs::read_dir(sidecar(&db.path, CONTENTS)).unwrap().count()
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
            assert!(db.blocked.is_some());
            assert!(db.apply_policy(StorePolicy::default()).is_err());
            drop(db);
            let _ = fs::remove_file(sidecar(&path, "-shm"));
            let mut db = Database::open(&path).unwrap();
            assert_eq!(db.revision().unwrap(), durable, "{case}");
            db.shutdown().unwrap();
        }
    }

    #[test]
    fn a_failed_change_keeps_entries_files_counters_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = admitting(&dir.path().join("history.db"));
        let small = insert(&mut db, b"small").unwrap();
        let text = "large ".repeat(20_000);
        let large = insert(&mut db, text.as_bytes()).unwrap();
        let (revision, held) = (db.revision().unwrap(), db.held);
        let result: BackendResult<()> = db.transaction(|db| {
            db.delete("byte_size>0", ())?;
            db.bump()?;
            Err(invalid_data("injected failure after the deletion"))
        });
        assert!(!result.unwrap_err().is_uncertain());
        assert!(db.blocked.is_none() && db.doomed.is_empty());
        assert_eq!(db.revision().unwrap(), revision);
        assert_eq!((db.held.regular, db.held.bytes), (held.regular, held.bytes));
        assert_eq!(bytes(&db, &small.id), b"small");
        assert_eq!(bytes(&db, &large.id), text.as_bytes());
        db.shutdown().unwrap();
    }

    /// The largest content of a row fills a row, and one byte more has a file.
    #[test]
    fn only_contents_above_the_limit_are_files_and_the_schema_insists() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = admitting(&dir.path().join("history.db"));
        insert(&mut db, &[b'a'; 64 * 1024]).unwrap();
        assert_eq!(files(&db), 0);
        insert(&mut db, &[b'b'; 64 * 1024 + 1]).unwrap();
        assert_eq!(files(&db), 1);
        let too_long = db.exec(
            "UPDATE payloads SET bytes=?1",
            params![vec![0_u8; 64 * 1024 + 1]],
        );
        assert!(too_long.is_err());
        db.shutdown().unwrap();
    }

    /// The counters say the same as counting, whatever happens.
    #[test]
    fn retention_counts_along_and_evicts_the_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = admitting(&dir.path().join("history.db"));
        db.apply_policy(StorePolicy {
            admission: true,
            max_entries: 12,
            max_favorites: 4,
            max_total_bytes: 400_000,
            ..StorePolicy::default()
        })
        .unwrap();
        // A made-up sequence that is the same in every run.
        let mut state = 7_u64;
        let mut random = move |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        let mut known: Vec<String> = Vec::new();
        for step in 0..200 {
            let any = known.get(random(16) as usize).cloned();
            let size = if random(4) == 0 {
                90_000
            } else {
                random(3000) as usize
            };
            let new = format!("{step} ").repeat(size / 4 + 1);
            match (random(8), any.and_then(|id| db.summary(&id, None).ok())) {
                (0, Some(it)) => db
                    .remove_many(&[EntryTarget {
                        opaque_id: it.id,
                        expected_revision: it.revision,
                    }])
                    .unwrap(),
                (1 | 2, Some(it)) => {
                    let _ = db.favorite(&it.id, it.revision, !it.favorite);
                }
                (3, Some(it)) => {
                    let prepared = Prepared::new("text/plain", new.as_bytes());
                    let body = if prepared.is_large() {
                        Body::File(db.contents().write(new.as_bytes()).unwrap())
                    } else {
                        Body::Row(new.clone().into_bytes())
                    };
                    let _ = db.replace(&it.id, it.revision, &prepared, body);
                }
                _ => {
                    let added = insert(&mut db, new.as_bytes()).unwrap();
                    known.insert(0, added.id);
                }
            }
            let kept = db.held;
            db.count().unwrap();
            assert_eq!(kept.regular, db.held.regular, "step {step}");
            assert_eq!(kept.favorites, db.held.favorites, "step {step}");
            assert_eq!(kept.bytes, db.held.bytes, "step {step}");
            assert!(kept.regular <= 12 && kept.favorites <= 4 && kept.bytes <= 400_000);
            let named = "SELECT count(*) FROM entries WHERE file IS NOT NULL";
            assert_eq!(
                files(&db) as i64,
                db.scalar(named, ()).unwrap(),
                "step {step}"
            );
        }
        db.shutdown().unwrap();
    }

    #[test]
    fn rows_and_files_are_matched_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        let mut db = admitting(&path);
        let mut large = Vec::new();
        for letter in ["a", "b", "c"] {
            let text = letter.repeat(70_000);
            large.push(insert(&mut db, text.as_bytes()).unwrap());
        }
        let named = |db: &Database, id: &str| {
            let rows = db
                .rows("SELECT file FROM entries WHERE id=?1", [id])
                .unwrap();
            sidecar(&path, CONTENTS).join(text(&rows[0], 0).unwrap())
        };
        let (gone, short) = (named(&db, &large[0].id), named(&db, &large[1].id));
        db.shutdown().unwrap();
        drop(db);
        fs::remove_file(&gone).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&short)
            .unwrap()
            .set_len(69_999)
            .unwrap();
        // A crash before the row was written leaves such a file, whole or in part.
        let contents = Contents::open(sidecar(&path, CONTENTS)).unwrap();
        contents.write(b"written before a crash").unwrap().keep();

        let mut db = Database::open(&path).unwrap();
        // Nothing is deleted by itself but what never was an entry.
        assert_eq!(files(&db), 2);
        assert_eq!(fs::metadata(&short).unwrap().len(), 69_999);
        assert_eq!(bytes(&db, &large[2].id), "c".repeat(70_000).as_bytes());
        for (lost, letter) in large.iter().zip(["a", "b"]) {
            db.summary(&lost.id, Some(lost.revision)).unwrap();
            assert!(db.get(&lost.id, None, None).is_err());
            // The same content copied again is a new entry, and the lost one is no obstacle.
            let text = letter.repeat(70_000);
            db.policy()
                .map(|it| StorePolicy {
                    admission: true,
                    ..it
                })
                .and_then(|it| db.apply_policy(it))
                .unwrap();
            let expected = db.expect(&Prepared::new("text/plain", text.as_bytes()));
            assert!(expected.unwrap().is_none());
            let again = insert(&mut db, text.as_bytes()).unwrap();
            assert_ne!(again.id, lost.id);
            assert_eq!(bytes(&db, &again.id), text.as_bytes());
        }
        db.shutdown().unwrap();
    }

    /// A crash right after the decision: the next start does the rest of the wipe.
    #[test]
    fn a_wipe_that_was_only_decided_is_finished_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.db");
        for by_reset in [false, true] {
            let mut db = admitting(&path);
            insert(&mut db, &[b'a'; 70_000]).unwrap();
            db.prepare_wipe().unwrap();
            replacement::decide(&path, replacement::WIPED).unwrap();
            fs::write(sidecar(&path, ".reset-1-wal"), b"made-up").unwrap();
            drop(db);
            if by_reset {
                assert!(reset(&path).unwrap().is_some());
            }
            let mut db = Database::open(&path).unwrap();
            assert_eq!((db.held.regular, files(&db)), (0, 0));
            assert!(!sidecar(&path, ".reset-1-wal").exists());
            assert!(!sidecar(&path, "-wiped").exists());
            db.shutdown().unwrap();
        }
    }

    /// Every file in `folder` with its bytes, but for the lock of the owner.
    fn everything(folder: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut all = std::collections::BTreeMap::new();
        for file in fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            if path.is_dir() {
                all.extend(everything(&path));
                all.insert(path, None);
            } else if path.extension().is_none_or(|it| it != "lock") {
                all.insert(path.clone(), Some(fs::read(path).unwrap()));
            }
        }
        all
    }
    fn copied(from: &Path, to: &Path) {
        for (path, bytes) in everything(from) {
            let to = to.join(path.strip_prefix(from).unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            match bytes {
                Some(bytes) => fs::write(to, bytes).unwrap(),
                None => fs::create_dir_all(to).unwrap(),
            }
        }
    }

    /// Damage is told apart from what may pass, and nothing happens to it.
    #[test]
    fn a_damaged_history_is_refused_and_left_as_it_is() {
        let made = tempfile::tempdir().unwrap();
        let path = made.path().join("history.db");
        let mut db = admitting(&path);
        for n in 0..300 {
            insert(&mut db, format!("made-up {n} ").repeat(200).as_bytes()).unwrap();
        }
        insert(&mut db, &[b'a'; 70_000]).unwrap();
        db.shutdown().unwrap();
        drop(db);
        let mut db = admitting(&path);
        for n in 0..20 {
            insert(&mut db, format!("later {n} ").repeat(200).as_bytes()).unwrap();
        }
        // As a kill leaves it: what was written last is only in the log.
        let killed = tempfile::tempdir().unwrap();
        copied(made.path(), killed.path());
        assert!(
            fs::metadata(sidecar(&killed.path().join("history.db"), "-wal"))
                .unwrap()
                .len()
                > 0
        );
        db.shutdown().unwrap();
        drop(db);
        type Damage = fn(&Path);
        let cases: [(&str, Damage); 10] = [
            ("gone", |it| fs::remove_file(it).unwrap()),
            ("empty", |it| fs::write(it, b"").unwrap()),
            ("gone, no contents", |it| {
                fs::remove_file(it).unwrap();
                fs::remove_dir_all(sidecar(it, CONTENTS)).unwrap();
            }),
            ("empty, no contents", |it| {
                fs::write(it, b"").unwrap();
                fs::remove_dir_all(sidecar(it, CONTENTS)).unwrap();
            }),
            ("cut to half a page", |it| {
                fs::write(it, &fs::read(it).unwrap()[..2048]).unwrap();
            }),
            ("cut to a few pages", |it| {
                fs::write(it, &fs::read(it).unwrap()[..4096 * 5]).unwrap();
            }),
            ("other header", |it| {
                let mut bytes = fs::read(it).unwrap();
                bytes[..16].fill(b'x');
                fs::write(it, bytes).unwrap();
            }),
            ("zeros", |it| {
                let length = fs::read(it).unwrap().len();
                fs::write(it, vec![0; length]).unwrap();
            }),
            ("first page", |it| {
                let mut bytes = fs::read(it).unwrap();
                bytes[100..4096].fill(0x5a);
                fs::write(it, bytes).unwrap();
            }),
            ("all other pages", |it| {
                let mut bytes = fs::read(it).unwrap();
                bytes[4096..].fill(0x5a);
                fs::write(it, bytes).unwrap();
            }),
        ];
        for (from, log) in [(&made, false), (&killed, true)] {
            for (name, damage) in cases {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("history.db");
                copied(from.path(), dir.path());
                damage(&path);
                let before = everything(dir.path());
                if !log && name.ends_with("no contents") {
                    // Nothing at all is left that anyone could lose.
                    Database::open(&path).unwrap().shutdown().unwrap();
                    continue;
                }
                if log && name == "first page" {
                    // The log has that page too, so nothing is lost.
                    let db = Database::open(&path).unwrap();
                    assert_eq!(db.held.regular, 321);
                    db.engine().unwrap().validate_schema().unwrap();
                    continue;
                }
                for _ in 0..2 {
                    // As the daemon opens it, on a thread, as the engine may panic.
                    let opened = crate::history_store::HistoryStore::open(&path);
                    let after = everything(dir.path());
                    let changed: Vec<_> = before
                        .keys()
                        .chain(after.keys())
                        .filter(|it| before.get(*it) != after.get(*it))
                        .collect();
                    assert!(changed.is_empty(), "{name}, log {log}: {changed:?}");
                    let error = opened
                        .err()
                        .unwrap_or_else(|| panic!("{name}, log {log}: opened"));
                    assert_eq!(error.kind, BackendErrorKind::Damaged, "{name}: {error}");
                    // A person is to decide about it, so it says what was found.
                    let said = error.to_string();
                    assert!(said.contains("database"), "{name}: {error}");
                    assert!(!said.contains("worker"), "{name}: {error}");
                }
            }
        }
        // Whoever wants a new one can have it.
        for gone in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("history.db");
            admitting(&path).shutdown().unwrap();
            fs::write(sidecar(&path, CONTENTS).join("made-up"), b"made-up").unwrap();
            if gone {
                fs::remove_file(&path).unwrap();
            }
            let aside = reset(&path).unwrap().unwrap();
            assert!(sidecar(&aside, CONTENTS).join("made-up").exists());
            assert_eq!(aside.exists(), !gone);
            Database::open(&path).unwrap().shutdown().unwrap();
        }
    }

    #[test]
    fn constraints_and_index_plans_are_enforced_by_real_engine() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Database::open(&dir.path().join("history.db")).unwrap();
        for refused in [
            "UPDATE effective_policy SET max_entry_bytes=67108865",
            "INSERT INTO payloads VALUES(1,x'00')",
        ] {
            assert!(db.exec(refused, ()).is_err(), "{refused}");
        }
        for (index, query) in [
            (
                "entries_order",
                "SELECT id FROM entries ORDER BY recency DESC LIMIT 1",
            ),
            (
                "entries_favorite_order",
                "SELECT id FROM entries e WHERE (?1=0 OR e.echo_source_id IS NULL) ORDER BY e.favorite DESC,e.recency DESC LIMIT 10",
            ),
            (
                "entries_favorite_order",
                "SELECT n FROM entries WHERE favorite=?1 AND recency<9 ORDER BY recency DESC LIMIT 10",
            ),
            (
                "entries_favorite_order",
                "SELECT n FROM entries WHERE favorite=?1 AND id<>'x' ORDER BY recency LIMIT 10",
            ),
            ("entries_dedup", ALIKE),
        ] {
            let plan: Vec<String> = db
                .rows(&format!("EXPLAIN QUERY PLAN {query}"), [0])
                .or_else(|_| db.rows(&format!("EXPLAIN QUERY PLAN {query}"), ()))
                .unwrap()
                .iter()
                .map(|row| text(row, 3).unwrap())
                .collect();
            assert!(
                plan.iter().any(|it| it.contains(index)),
                "{query}: {plan:?}"
            );
            let sorts = |it: &String| it.contains("SORTER") || it.contains("TEMP B-TREE");
            assert!(!plan.iter().any(sorts), "{query}: {plan:?}");
        }
        db.shutdown().unwrap();
    }
}
