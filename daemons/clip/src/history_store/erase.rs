//! Overwrites what deleted rows leave behind in the database file.
//!
//! The engine only forgets a deleted row: its bytes stay in the free space of a page, in a
//! page on the free list, and behind the end of a long value, until something else is
//! written there. It cannot overwrite them (`tests/turso_facts.rs` fails once it can, and
//! this file can go then), so this is done to the closed file.
//!
//! The bytes that no row and no page uses are found by walking every tree from its root.
//! Only they are written to, and always with zeros. So
//!
//! - a kill or a loss of power at any byte of it leaves a sound database with every row;
//!   the next time finishes the work,
//! - nothing is written unless the file is of the one form this daemon makes and every page
//!   of it was accounted for,
//! - no row can come in between the walk and the writing: one thread does all work on the
//!   database, it has closed the engine for this, the store's lock keeps other stores out,
//!   and [`alone`] takes the lock that this engine and SQLite have for as long as they use
//!   a database. Whatever was done before that lock is seen, see [`as_it_was`].
//!
//! Someone who reads the file without that lock, as a copying program does, is not noticed.
//! Such a reader sees every row, and zeros where bytes were free: no byte of a row or of a
//! page in use is ever written to, not even with what it is. Only who still follows an older
//! state of the file, whose rows are deleted by now, finds zeros in their place; the engine's
//! own writing does the same to them. Someone who writes without any lock would damage the
//! file at any time, with or without this.
//!
//! The person who deletes does not wait for it: see [`Schedule`].
//!
//! The form is that of SQLite, <https://sqlite.org/fileformat2.html>.
use super::{
    database::Database,
    engine::Engine,
    files::{SIDECARS, sidecar},
};
use crate::backend::{BackendError, BackendResult, operation_error};
use rustix::fs::{FlockOperation, fcntl_lock};
use std::{
    fs::{self, File},
    io::{self, Error, ErrorKind},
    ops::Range,
    os::unix::fs::{FileExt, MetadataExt},
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// After a deletion, this long without another one, so that several are erased together.
const QUIET: Duration = Duration::from_secs(1);
/// But never longer than this after the first.
const LATEST: Duration = Duration::from_secs(5);

/// What the store has overwritten since it was opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Erasures {
    /// Something was deleted and will be overwritten in a moment.
    pub waiting: bool,
    pub finished: u64,
    /// Files that were left as they are, because something about them was not as expected.
    /// The next deletion or start tries again.
    pub refused: u64,
    pub bytes: u64,
}

#[cfg(test)]
type Act = Box<dyn FnOnce(&Path) + Send>;

/// When to erase. The answer to a deletion does not wait for it.
#[derive(Default)]
pub(super) struct Schedule {
    off: bool,
    /// The first and the last deletion that wait for it.
    wanted: Option<(Instant, Instant)>,
    done: Erasures,
    /// What someone else does with the file just when nobody has the lock.
    #[cfg(test)]
    meanwhile: Option<Act>,
}
impl Schedule {
    fn want(&mut self, now: Instant) {
        if !self.off {
            let first = self.wanted.map_or(now, |(first, _)| first);
            self.wanted = Some((first, now));
        }
    }
    fn due(&self) -> Option<Instant> {
        self.wanted
            .map(|(first, last)| (last + QUIET).min(first + LATEST))
    }
}

impl Database {
    pub(super) fn leave_deleted_bytes(&mut self) {
        self.schedule.off = true;
        self.schedule.wanted = None;
    }
    #[cfg(test)]
    pub(super) fn before_the_lock(&mut self, act: impl FnOnce(&Path) + Send + 'static) {
        self.schedule.meanwhile = Some(Box::new(act));
    }
    pub(super) fn erasures(&self) -> Erasures {
        Erasures {
            waiting: self.schedule.wanted.is_some(),
            ..self.schedule.done
        }
    }
    /// A person has deleted something, or something was left from before.
    pub(super) fn want_erased(&mut self) {
        if self.held.residue {
            self.schedule.want(Instant::now());
        }
    }
    /// Everything was replaced by a new file.
    pub(super) fn nothing_to_erase(&mut self) {
        self.schedule.wanted = None;
    }
    /// How long until [`Self::erase`] is to be called.
    pub(super) fn erase_in(&self) -> Option<Duration> {
        let due = self.schedule.due()?;
        Some(due.saturating_duration_since(Instant::now()))
    }
    /// At the end of the store, whoever deleted it.
    pub(super) fn erase_rest(&mut self) {
        if self.held.residue && !self.schedule.off {
            self.erase();
        }
    }
    /// Overwrite what deleted rows left in the database file. This never fails for anyone:
    /// the rows are gone in any case.
    pub(super) fn erase(&mut self) {
        self.schedule.wanted = None;
        if self.blocked {
            return;
        }
        let start = Instant::now();
        match self.erase_file() {
            Ok(bytes) => {
                self.schedule.done.finished += 1;
                self.schedule.done.bytes += bytes;
                tracing::debug!(bytes, time = ?start.elapsed(), "Deleted clipboard rows erased");
            }
            Err(error) => {
                self.schedule.done.refused += 1;
                tracing::warn!(
                    %error,
                    "Bytes of deleted clipboard rows are still in the history file; the next deletion or start tries again"
                );
            }
        }
    }
    fn erase_file(&mut self) -> BackendResult<u64> {
        let engine = self.engine()?;
        engine.checkpoint()?;
        let (roots, header) = (engine.roots()?, engine.header()?);
        // The engine has pages in its memory and would write their old bytes again.
        let Some(engine) = self.engine.take() else {
            return Err(BackendError::unavailable("History database is closed"));
        };
        let erased = engine.close().and_then(|file| {
            #[cfg(test)]
            if let Some(meanwhile) = self.schedule.meanwhile.take() {
                meanwhile(&self.path);
            }
            let free = alone(&file)
                .and_then(|()| as_it_was(&file, &self.path, &header))
                .and_then(|()| Walk::over(&file, &roots))
                .map_err(operation_error)?;
            overwrite(&file, &free.garbage).map_err(|error| {
                // The disk refuses to write to the history.
                self.blocked = true;
                operation_error(error)
            })
        });
        // Someone may be looking at the file in this moment. If that takes them longer, the
        // next one who asks for something opens it.
        if erased.is_ok() {
            self.engine = Engine::reopen(&self.path).ok();
        }
        let start = Instant::now();
        while let Err(error) = self.open_again() {
            if self.blocked || start.elapsed() > QUIET {
                return Err(error);
            }
            thread::sleep(QUIET / 20);
        }
        // Not again and again, if it was refused.
        self.schedule.wanted = None;
        let erased = erased?;
        self.write("UPDATE store_meta SET residue=0 WHERE id=1", ())?;
        self.held.residue = false;
        Ok(erased)
    }
}

/// The only size of a page that the engine is asked for here.
const PAGE: usize = 4096;
pub(super) const HEADER: usize = 100;
/// The numbers of the header that say how to read the file, as this daemon's files have
/// them: size of a page; version for writing and reading; bytes kept free in each page; how
/// much of a long value is in its row; then, each of four bytes, the version of the schema,
/// that no page is moved by itself, the encoding of texts, and again the moving of pages.
const FORM: [(usize, &[u8]); 6] = [
    (0, b"SQLite format 3\0"),
    (16, &[0x10, 0, 2, 2, 0, 64, 32, 32]),
    (44, &[0, 0, 0, 4]),
    (52, &[0, 0, 0, 0]),
    (56, &[0, 0, 0, 1]),
    (64, &[0, 0, 0, 0]),
];

fn unknown(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_owned())
}

fn short(bytes: &[u8], at: usize) -> io::Result<usize> {
    let bytes = bytes.get(at..at + 2).ok_or_else(|| unknown("cut short"))?;
    Ok(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

fn long(bytes: &[u8], at: usize) -> io::Result<u32> {
    let bytes = bytes.get(at..at + 4).ok_or_else(|| unknown("cut short"))?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// A number of up to nine bytes, and how many it took.
fn varint(bytes: &[u8], at: usize) -> io::Result<(u64, usize)> {
    let mut value = 0_u64;
    for index in 0..9 {
        let byte = *bytes.get(at + index).ok_or_else(|| unknown("cut short"))?;
        if index == 8 {
            return Ok((value << 8 | u64::from(byte), 9));
        }
        value = value << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    unreachable!("a varint ends with its ninth byte")
}

/// Refuse if anyone else could read or write the database. The lock goes when `file` is
/// closed.
fn alone(file: &File) -> io::Result<()> {
    // The lock that this engine and SQLite take while they have a database open.
    fcntl_lock(file, FlockOperation::NonBlockingLockExclusive)
        .map_err(|_| unknown("someone else has it open"))?;
    // Which says nothing about the process itself.
    let this = file.metadata()?;
    let mut open = 0;
    for entry in fs::read_dir("/proc/self/fd")? {
        // One of them is the folder itself, and others may be closed meanwhile.
        if let Ok(it) = fs::metadata(entry?.path())
            && (it.dev(), it.ino()) == (this.dev(), this.ino())
        {
            open += 1;
        }
    }
    if open != 1 {
        return Err(unknown("it is still open in this process"));
    }
    Ok(())
}

/// Refuse if anything happened to the closed database since the engine gave its roots and
/// this `header`: between its lock and that of [`alone`], anyone could have the file. A new
/// version of the schema is in the header, so the roots are still right. What has only
/// changed rows and left no log is no harm, as the walk reads the file that is there now.
fn as_it_was(file: &File, path: &Path, header: &[u8; HEADER]) -> io::Result<()> {
    let mut now = [0; HEADER];
    file.read_exact_at(&mut now, 0)?;
    if now != *header {
        return Err(unknown("someone else has written to it"));
    }
    // Not by opening it: to close it again would give up the lock.
    let (this, named) = (file.metadata()?, fs::symlink_metadata(path)?);
    if (this.dev(), this.ino(), this.nlink()) != (named.dev(), named.ino(), 1) {
        return Err(unknown("it is not the only one of its name"));
    }
    for suffix in SIDECARS {
        match fs::symlink_metadata(sidecar(path, suffix)) {
            Ok(side) if side.len() > 0 => {
                return Err(unknown(&format!("there is something in its {suffix}")));
            }
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

fn overwrite(file: &File, garbage: &[Range<u64>]) -> io::Result<u64> {
    let mut erased = 0;
    for range in garbage {
        let length = range.end - range.start;
        file.write_all_at(&[0; PAGE][..length as usize], range.start)?;
        erased += length;
    }
    if erased > 0 {
        file.sync_all()?;
    }
    Ok(erased)
}

struct Walk<'a> {
    file: &'a File,
    /// By page number; `true` once something uses the page.
    used: Vec<bool>,
    /// Bytes of the file that are free but not zero, never more than a page together.
    garbage: Vec<Range<u64>>,
    free_pages: u32,
    /// How many free blocks and pages of long values were met, for a test.
    #[cfg(test)]
    met: [usize; 2],
}

impl<'a> Walk<'a> {
    fn over(file: &'a File, roots: &[u32]) -> io::Result<Self> {
        let mut header = [0; HEADER];
        file.read_exact_at(&mut header, 0)?;
        if FORM
            .iter()
            .any(|(at, form)| !header[*at..].starts_with(form))
        {
            return Err(unknown("its header is not the one this daemon makes"));
        }
        let length = file.metadata()?.len();
        let pages = long(&header, 28)?;
        if length != u64::from(pages) * PAGE as u64 {
            return Err(unknown("its length is not that of its pages"));
        }
        let mut walk = Walk {
            file,
            used: vec![false; pages as usize + 1],
            garbage: Vec::new(),
            free_pages: 0,
            #[cfg(test)]
            met: [0; 2],
        };
        walk.free_list(long(&header, 32)?)?;
        if walk.free_pages != long(&header, 36)? {
            return Err(unknown("the free list has another length"));
        }
        let mut trees = vec![(1, None)];
        trees.extend(roots.iter().map(|root| (*root, None)));
        while let Some((page, table)) = trees.pop() {
            walk.tree_page(page, table, &mut trees)?;
        }
        // Page 0 does not exist. The one with the lock byte, at 1 GiB, is never used.
        let lock_page = (1 << 30) / PAGE + 1;
        let mut pages = walk.used.iter().enumerate().skip(1);
        if pages.any(|(page, used)| !*used && page != lock_page) {
            return Err(unknown("a page belongs to nothing"));
        }
        Ok(walk)
    }

    /// Read a page that nothing else may use.
    fn take(&mut self, page: u32) -> io::Result<Vec<u8>> {
        match self.used.get_mut(page as usize) {
            Some(used) if page != 0 && !*used => *used = true,
            _ => return Err(unknown("a page is used twice or does not exist")),
        }
        let mut bytes = vec![0; PAGE];
        self.file.read_exact_at(&mut bytes, self.offset(page))?;
        Ok(bytes)
    }

    fn offset(&self, page: u32) -> u64 {
        u64::from(page - 1) * PAGE as u64
    }

    /// Note the bytes `free` of a page, unless they are zero already.
    fn note(&mut self, page: u32, bytes: &[u8], free: Range<usize>) {
        let start = bytes[free.clone()].iter().position(|byte| *byte != 0);
        let end = bytes[free.clone()].iter().rposition(|byte| *byte != 0);
        if let (Some(start), Some(end)) = (start, end) {
            let offset = self.offset(page) + free.start as u64;
            self.garbage
                .push(offset + start as u64..offset + end as u64 + 1);
        }
    }

    fn free_list(&mut self, mut trunk: u32) -> io::Result<()> {
        while trunk != 0 {
            let bytes = self.take(trunk)?;
            let count = long(&bytes, 4)? as usize;
            let end = count.saturating_mul(4).saturating_add(8);
            if end > PAGE {
                return Err(unknown("the free list is too long"));
            }
            self.free_pages += 1;
            self.note(trunk, &bytes, end..PAGE);
            for index in 0..count {
                let leaf = long(&bytes, 8 + index * 4)?;
                let bytes = self.take(leaf)?;
                self.free_pages += 1;
                self.note(leaf, &bytes, 0..PAGE);
            }
            trunk = long(&bytes, 0)?;
        }
        Ok(())
    }

    /// A page of the tree of a table or an index, if it is known of which. Its children go
    /// to `trees`.
    fn tree_page(
        &mut self,
        page: u32,
        table: Option<bool>,
        trees: &mut Vec<(u32, Option<bool>)>,
    ) -> io::Result<()> {
        let bytes = self.take(page)?;
        let start = if page == 1 { HEADER } else { 0 };
        let kind = bytes[start];
        let (interior, is_table) = match kind {
            0x02 => (true, false),
            0x05 => (true, true),
            0x0a => (false, false),
            0x0d => (false, true),
            _ => return Err(unknown("a page of a tree has no known type")),
        };
        if table.is_some_and(|table| table != is_table) {
            return Err(unknown("a table and an index share a page"));
        }
        let count = short(&bytes, start + 3)?;
        let pointers = start + if interior { 12 } else { 8 };
        let mut children = Vec::new();
        if interior {
            children.push(long(&bytes, start + 8)?);
        }
        // What is taken in the page, and how much of it from its start is in use.
        let mut taken = Vec::with_capacity(count + 1);
        for index in 0..count {
            let at = short(&bytes, pointers + index * 2)?;
            let size = self.cell(&bytes, at, interior, is_table, &mut children)?;
            taken.push((at..at + size, size));
        }
        // The engine finds its way through free blocks by their first four bytes.
        let mut block = short(&bytes, start + 1)?;
        while block != 0 {
            let (next, size) = (short(&bytes, block)?, short(&bytes, block + 2)?);
            if next != 0 && next <= block || size < 4 {
                return Err(unknown("the free blocks of a page are out of order"));
            }
            taken.push((block..block + size, 4));
            block = next;
            #[cfg(test)]
            {
                self.met[0] += 1;
            }
        }
        taken.sort_unstable_by_key(|(range, _)| range.start);
        // First comes what was never given out or was given back, and between the cells
        // remain pieces that are too short to be a block. The page has a count of those.
        let mut end = pointers + count * 2;
        let content = short(&bytes, start + 5)?;
        if content < end || content > PAGE {
            return Err(unknown("the cells of a page begin at a wrong place"));
        }
        self.note(page, &bytes, end..content);
        end = content;
        let mut pieces = 0;
        for (range, used) in taken {
            if range.start < end || range.end > PAGE {
                return Err(unknown("the cells of a page overlap"));
            }
            pieces += range.start - end;
            self.note(page, &bytes, end..range.start);
            self.note(page, &bytes, range.start + used..range.end);
            end = range.end;
        }
        self.note(page, &bytes, end..PAGE);
        pieces += PAGE - end;
        if pieces != usize::from(bytes[start + 7]) {
            return Err(unknown("a page has bytes that belong to nothing"));
        }
        trees.extend(children.into_iter().map(|child| (child, Some(is_table))));
        Ok(())
    }

    /// The size of the cell at `at`. The rest of a long value is followed.
    fn cell(
        &mut self,
        bytes: &[u8],
        at: usize,
        interior: bool,
        table: bool,
        children: &mut Vec<u32>,
    ) -> io::Result<usize> {
        let mut size = 0;
        if interior {
            children.push(long(bytes, at)?);
            size = 4;
            if table {
                return Ok(size + varint(bytes, at + size)?.1);
            }
        }
        let (payload, taken) = varint(bytes, at + size)?;
        size += taken;
        if table {
            size += varint(bytes, at + size)?.1;
        }
        let payload = usize::try_from(payload).map_err(|_| unknown("a value is too long"))?;
        let local = local(payload, table);
        size += local;
        if local < payload {
            self.overflow(long(bytes, at + size)?, payload - local)?;
            size += 4;
        }
        // A cell never takes less, so that a free block fits where it was.
        Ok(size.max(4))
    }

    fn overflow(&mut self, mut page: u32, mut left: usize) -> io::Result<()> {
        while left > 0 {
            let bytes = self.take(page)?;
            #[cfg(test)]
            {
                self.met[1] += 1;
            }
            let here = left.min(PAGE - 4);
            self.note(page, &bytes, 4 + here..PAGE);
            left -= here;
            page = long(&bytes, 0)?;
        }
        if page != 0 {
            return Err(unknown("a value goes on after its end"));
        }
        Ok(())
    }
}

/// How much of a value is in the page of its row.
fn local(payload: usize, table: bool) -> usize {
    let most = if table {
        PAGE - 35
    } else {
        (PAGE - 12) * 64 / 255 - 23
    };
    if payload <= most {
        return payload;
    }
    let least = (PAGE - 12) * 32 / 255 - 23;
    let wanted = least + (payload - least) % (PAGE - 4);
    if wanted <= most { wanted } else { least }
}

/// Another process that has a database open, until this is dropped.
#[cfg(test)]
pub(super) struct Holder(std::process::Child);
#[cfg(test)]
impl Holder {
    const PATH: &str = "CLIP_ERASE_HOLDS";
    pub fn of(path: &Path) -> Self {
        let mark = path.with_extension("held");
        let _ = fs::remove_file(&mark);
        let this = Self(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "history_store::erase::tests::holds_a_file"])
                .env(Self::PATH, path)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let start = Instant::now();
        while !mark.exists() {
            assert!(start.elapsed() < Duration::from_secs(60));
            thread::sleep(Duration::from_millis(5));
        }
        this
    }
}
#[cfg(test)]
impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        backend::EntryTarget,
        history_store::{
            StorePolicy,
            prepared::{Body, Prepared},
        },
    };
    use futures_lite::future::block_on;
    use std::collections::BTreeMap;
    use turso::{Connection, params};

    /// A made-up sequence that is the same in every run.
    struct Random(u64);
    impl Random {
        fn below(&mut self, end: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % end
        }
    }

    async fn numbers(connection: &Connection, sql: &str) -> Vec<i64> {
        let mut rows = connection.query(sql, ()).await.unwrap();
        let mut result = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            result.push(row.get(0).unwrap());
        }
        result
    }

    /// Work on the database at `path` with `f`, close it, and give back its root pages.
    fn with(path: &Path, f: impl AsyncFnOnce(&Connection)) -> Vec<u32> {
        block_on(async {
            let database = turso::Builder::new_local(path.to_str().unwrap())
                .with_io(turso::IoBackend::Syscall)
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            f(&connection).await;
            let mut rows = connection
                .query("PRAGMA integrity_check", ())
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            assert_eq!(row.get::<String>(0).unwrap(), "ok");
            drop(rows);
            let checkpoint = numbers(&connection, "PRAGMA wal_checkpoint(TRUNCATE)").await;
            assert_eq!(checkpoint, [0]);
            let roots = "SELECT rootpage FROM sqlite_schema WHERE rootpage<>0";
            let roots = numbers(&connection, roots).await;
            roots.into_iter().map(|root| root as u32).collect()
        })
    }

    /// What the erasing does to a closed file that nobody else has touched.
    fn erase_free_space(file: &File, roots: &[u32]) -> io::Result<u64> {
        alone(file)?;
        overwrite(file, &Walk::over(file, roots)?.garbage)
    }

    /// What the database has to hold: by its number, the text of a row and the length of
    /// its bytes, which both follow from the number.
    type Model = BTreeMap<i64, (String, usize)>;
    fn bytes(n: i64, length: usize) -> Vec<u8> {
        format!("[{n}]").into_bytes().repeat(length)
    }
    /// Every row, by the tables and by an index.
    fn assert_holds(path: &Path, model: &Model) {
        with(path, async |it| {
            let mut rows = it
                .query("SELECT n,text,bytes FROM a ORDER BY n", ())
                .await
                .unwrap();
            for (n, (text, length)) in model {
                let row = rows.next().await.unwrap().expect("a row is gone");
                assert_eq!(row.get::<i64>(0).unwrap(), *n);
                assert_eq!(row.get::<String>(1).unwrap(), *text);
                assert!(row.get::<Vec<u8>>(2).unwrap() == bytes(*n, *length), "{n}");
            }
            assert!(rows.next().await.unwrap().is_none());
            drop(rows);
            assert_eq!(
                numbers(it, "SELECT count(*) FROM b").await,
                [model.len() as i64]
            );
            for (n, (text, _)) in model {
                for sql in [
                    "SELECT n FROM a WHERE text=?1",
                    "SELECT n FROM b WHERE name=?1",
                ] {
                    let mut rows = it.query(sql, [text.as_str()]).await.unwrap();
                    let row = rows.next().await.unwrap().expect("not in the index");
                    assert_eq!(row.get::<i64>(0).unwrap(), *n);
                }
            }
        });
    }
    fn open(path: &Path) -> File {
        File::options().read(true).write(true).open(path).unwrap()
    }

    /// Rows of every size come and go. After each round, every row that is left must be
    /// what it was, and no text of any other may be in the file. The same must hold for an
    /// erasing that was cut off at any byte, once it is done again.
    ///
    /// If this fails after a new version of the engine, that version writes something that
    /// `Walk` does not know.
    #[test]
    fn deleted_rows_are_gone_and_every_other_is_as_it_was() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("made-up.db");
        let cut = directory.path().join("cut-off.db");
        let mut random = Random(11);
        with(&path, async |it| {
            for sql in [
                "CREATE TABLE a(n INTEGER PRIMARY KEY, text TEXT, bytes BLOB)",
                "CREATE INDEX a_text ON a(text)",
                "CREATE TABLE b(name TEXT PRIMARY KEY, n INTEGER)",
            ] {
                it.execute(sql, ()).await.unwrap();
            }
        });
        let mut model = Model::new();
        let (mut next, mut met, mut most_free) = (0_i64, [0; 2], 0);
        for round in 0..14 {
            let roots = with(&path, async |it| {
                it.execute("BEGIN", ()).await.unwrap();
                for _ in 0..60 {
                    next += 1;
                    let size = match random.below(5) {
                        0 => random.below(60_000),
                        1 | 2 => random.below(5000),
                        _ => random.below(100),
                    };
                    let length = 1 + size as usize / 5;
                    let text = format!("<{next}>").repeat(1 + random.below(40) as usize);
                    let row = params![next, text.as_str(), bytes(next, length)];
                    it.execute("INSERT INTO a VALUES(?1,?2,?3)", row)
                        .await
                        .unwrap();
                    it.execute("INSERT INTO b VALUES(?1,?2)", params![text.as_str(), next])
                        .await
                        .unwrap();
                    model.insert(next, (text, length));
                }
                // Mostly some go, sometimes nearly all.
                let gone = if round % 5 == 4 { 97 } else { 35 };
                let all: Vec<_> = model.keys().copied().collect();
                for n in all {
                    if random.below(100) < gone {
                        model.remove(&n);
                        it.execute("DELETE FROM a WHERE n=?1", [n]).await.unwrap();
                        it.execute("DELETE FROM b WHERE n=?1", [n]).await.unwrap();
                    }
                }
                it.execute("COMMIT", ()).await.unwrap();
            });
            let before = fs::read(&path).unwrap();
            let garbage = {
                let file = open(&path);
                let walk = Walk::over(&file, &roots).unwrap();
                met = [met[0] + walk.met[0], met[1] + walk.met[1]];
                most_free = most_free.max(walk.free_pages);
                walk.garbage
            };
            let erased = erase_free_space(&open(&path), &roots).unwrap();
            assert!(erased > 0);
            assert_eq!(erase_free_space(&open(&path), &roots).unwrap(), 0);
            let done = fs::read(&path).unwrap();
            assert_holds(&path, &model);
            // Nobody can see anything else change, whether they have a lock or not.
            let mut expected = before.clone();
            for range in &garbage {
                expected[range.start as usize..range.end as usize].fill(0);
            }
            assert!(done == expected);

            for part in done.split(|byte| b"<[".contains(byte)).skip(1) {
                // A number that a page boundary cuts is not one.
                let end = part.iter().position(|byte| b">]".contains(byte));
                let number = end.and_then(|end| std::str::from_utf8(&part[..end]).ok());
                if let Some(n) = number.and_then(|it| it.parse::<i64>().ok()) {
                    assert!(model.contains_key(&n), "round {round}: row {n} is left");
                }
            }

            for _ in 0..3 {
                let mut left = random.below(erased);
                let mut half = before.clone();
                for range in &garbage {
                    let length = left.min(range.end - range.start);
                    half[range.start as usize..][..length as usize].fill(0);
                    left -= length;
                }
                fs::write(&cut, half).unwrap();
                assert_holds(&cut, &model);
                erase_free_space(&open(&cut), &roots).unwrap();
                assert!(fs::read(&cut).unwrap() == done, "round {round}");
            }
        }
        // Otherwise this has not tested what it is for.
        assert!(met[0] > 50 && met[1] > 500 && most_free > 100, "{met:?}");
    }

    fn some_rows(path: &Path) -> Vec<u32> {
        with(path, async |it| {
            it.execute("CREATE TABLE a(n INTEGER PRIMARY KEY, bytes BLOB)", ())
                .await
                .unwrap();
            for n in 0..50 {
                it.execute("INSERT INTO a VALUES(?1,zeroblob(3000))", [n])
                    .await
                    .unwrap();
            }
            it.execute("DELETE FROM a WHERE n>20", ()).await.unwrap();
        })
    }

    #[test]
    fn a_file_with_anything_unknown_is_not_touched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("made-up.db");
        let roots = some_rows(&path);
        let good = fs::read(&path).unwrap();
        // Without the root of a table its pages belong to nothing, and none is in two.
        for wrong in [&[][..], &[roots[0], roots[0]], &[roots[0], 9999], &[0]] {
            assert!(erase_free_space(&open(&path), wrong).is_err(), "{wrong:?}");
        }
        assert_eq!(fs::read(&path).unwrap(), good);
        let page = (roots[0] as usize - 1) * PAGE;
        let free = (long(&good, 32).unwrap() as usize - 1) * PAGE;
        for (at, value) in [
            (0, b'X'),
            // Size of a page, versions, reserved bytes, shares of a long value.
            (16, 0x20),
            (18, 1),
            (19, 3),
            (20, 8),
            (21, 65),
            // Pages, free pages, version of the schema, moving pages, encoding.
            (31, 0),
            (35, 1),
            (39, 0),
            (47, 5),
            (55, 1),
            (59, 2),
            (67, 1),
            // A page: its type, first free block, cells, their start, pieces, a child.
            (page, 7),
            (page, 0x0a),
            (page + 1, 0xff),
            (page + 4, 0xff),
            (page + 6, 0x01),
            (page + 7, 9),
            (page + 8, 0xff),
            (free + 7, 0),
            (free + 11, 0),
        ] {
            let mut bad = good.clone();
            assert_ne!(bad[at], value, "byte {at}");
            bad[at] = value;
            fs::write(&path, &bad).unwrap();
            assert!(erase_free_space(&open(&path), &roots).is_err(), "byte {at}");
            assert!(fs::read(&path).unwrap() == bad);
        }
        for length in [good.len() - 100, good.len() - PAGE, good.len() + PAGE] {
            let mut bad = good.clone();
            bad.resize(length, 0);
            fs::write(&path, &bad).unwrap();
            assert!(erase_free_space(&open(&path), &roots).is_err());
            assert!(fs::read(&path).unwrap() == bad);
        }
        fs::write(&path, &good).unwrap();
        assert!(erase_free_space(&open(&path), &roots).is_ok());
    }

    #[test]
    fn a_file_that_anyone_else_has_is_not_touched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("made-up.db");
        let roots = some_rows(&path);
        let good = fs::read(&path).unwrap();
        let refused = || {
            let refused = erase_free_space(&open(&path), &roots).unwrap_err();
            assert!(fs::read(&path).unwrap() == good);
            refused.to_string()
        };
        let second = open(&path);
        assert!(refused().contains("this process"));
        drop(second);

        let other = Holder::of(&path);
        let reason = refused();
        drop(other);
        assert!(reason.contains("someone else"), "{reason}");
        assert!(erase_free_space(&open(&path), &roots).unwrap() > 0);
    }
    /// The process of a [`Holder`]. In a normal run it does nothing.
    #[test]
    fn holds_a_file() {
        let Some(path) = std::env::var_os(Holder::PATH) else {
            return;
        };
        let path = Path::new(&path);
        let database = block_on(
            turso::Builder::new_local(path.to_str().unwrap())
                .with_io(turso::IoBackend::Syscall)
                .build(),
        );
        assert!(database.is_ok());
        fs::write(path.with_extension("held"), "").unwrap();
        // Until the other end is closed.
        let _ = io::stdin().read_line(&mut String::new());
    }

    /// A history with one entry, and what one deletion left in its file.
    fn with_garbage(path: &Path) -> Database {
        let mut db = Database::open(path).unwrap();
        let policy = StorePolicy {
            admission: true,
            ..StorePolicy::default()
        };
        db.apply_policy(policy).unwrap();
        let [_, gone] = ["made-up kept", "made-up gone"].map(|text| {
            let new = Prepared::new("text/plain", text.as_bytes());
            db.insert(&new, Body::Row(text.into())).unwrap()
        });
        db.remove_many(&[EntryTarget {
            opaque_id: gone.id,
            expected_revision: gone.revision,
        }])
        .unwrap();
        db
    }
    fn has_garbage(path: &Path) -> bool {
        let bytes = fs::read(path).unwrap();
        bytes.windows(12).any(|it| it == b"made-up gone")
    }

    /// For a moment nobody has the lock: the engine is closed, and the erasing has not
    /// begun.
    #[test]
    fn what_someone_does_just_before_the_lock_is_seen() {
        fn renewed(path: &Path) {
            let copy = path.with_extension("copy");
            fs::copy(path, &copy).unwrap();
            fs::rename(copy, path).unwrap();
        }
        fn linked(path: &Path) {
            fs::hard_link(path, path.with_extension("link")).unwrap();
        }
        fn written(path: &Path, sql: &str) {
            block_on(async {
                let database = turso::Builder::new_local(path.to_str().unwrap());
                let connection = database.build().await.unwrap().connect().unwrap();
                connection.execute(sql, ()).await.unwrap();
            });
            assert!(fs::metadata(sidecar(path, "-wal")).unwrap().len() > 0);
        }
        type Named = (&'static str, fn(&Path));
        let acts: [Named; 7] = [
            ("a row", |it| {
                written(it, "UPDATE store_meta SET sequence=sequence+1");
            }),
            ("a table", |it| written(it, "CREATE TABLE more(n)")),
            ("another file", renewed),
            ("a second name", linked),
            ("-shm", |it| fs::write(sidecar(it, "-shm"), "x").unwrap()),
            ("-tshm", |it| fs::write(sidecar(it, "-tshm"), "x").unwrap()),
            ("-journal", |it| {
                fs::write(sidecar(it, "-journal"), "x").unwrap();
            }),
        ];
        let mut unseen = Vec::new();
        for (what, act) in acts {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().canonicalize().unwrap().join("history.db");
            let mut db = with_garbage(&path);
            db.before_the_lock(act);
            db.erase();
            if db.schedule.done.refused != 1 || !has_garbage(&path) {
                unseen.push(what);
            }
        }
        assert!(unseen.is_empty(), "{unseen:?}");
    }

    #[test]
    fn deletions_in_a_row_are_erased_together_but_not_put_off_for_ever() {
        let start = Instant::now();
        let at = |tenths: u32| start + Duration::from_millis(100) * tenths;
        let mut schedule = Schedule::default();
        assert_eq!(schedule.due(), None);
        for (deletion, due) in [(0, 10), (5, 15), (14, 24), (43, 50), (49, 50)] {
            schedule.want(at(deletion));
            assert_eq!(schedule.due(), Some(at(due)));
        }
        schedule.off = true;
        schedule.wanted = None;
        schedule.want(at(60));
        assert_eq!(schedule.due(), None);
    }
}
