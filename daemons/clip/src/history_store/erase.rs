//! Overwrites what deleted rows leave behind in a database file.
//!
//! The engine only forgets a deleted row: its bytes stay in the free space of a page, in a
//! page on the free list, and behind the end of a long value, until something else is
//! written there. The engine cannot overwrite them (`tests/turso_facts.rs` checks that this
//! is still so), so this module does it on the closed file.
//!
//! It walks every tree from its root and finds the bytes that no row and no page uses.
//! Only those are written to, always with zeros. So a crash in the middle leaves an intact
//! database that is partly erased, and doing it again finishes it. Nothing is written
//! unless every page of the file was accounted for first.
//!
//! The layout is that of SQLite, <https://sqlite.org/fileformat2.html>.
use std::{
    fs::File,
    io::{self, Error, ErrorKind},
    ops::Range,
    os::unix::fs::FileExt,
};

const HEADER_BYTES: usize = 100;

fn damaged(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("History file: {what}"))
}

fn short(bytes: &[u8], at: usize) -> io::Result<usize> {
    let bytes = bytes.get(at..at + 2).ok_or_else(|| damaged("cut short"))?;
    Ok(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

fn long(bytes: &[u8], at: usize) -> io::Result<u32> {
    let bytes = bytes.get(at..at + 4).ok_or_else(|| damaged("cut short"))?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// A number of up to nine bytes, and how many it took.
fn varint(bytes: &[u8], at: usize) -> io::Result<(u64, usize)> {
    let mut value = 0_u64;
    for index in 0..9 {
        let byte = *bytes.get(at + index).ok_or_else(|| damaged("cut short"))?;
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

struct Walk<'a> {
    file: &'a File,
    page_size: usize,
    usable: usize,
    /// By page number; `true` once something uses the page.
    used: Vec<bool>,
    /// Bytes of the file that are free but not zero.
    garbage: Vec<Range<u64>>,
}

/// Erase the free space of the closed and checkpointed database `file`. `roots` are the
/// root pages of its tables and indexes. Returns how many bytes were overwritten.
pub(super) fn erase_free_space(file: &File, roots: &[u32]) -> io::Result<u64> {
    let mut header = [0; HEADER_BYTES];
    file.read_exact_at(&mut header, 0)?;
    let page_size = match short(&header, 16)? {
        1 => 65_536,
        size => size,
    };
    let length = file.metadata()?.len();
    let pages = length / page_size.max(1) as u64;
    if !header.starts_with(b"SQLite format 3\0")
        || !page_size.is_power_of_two()
        || page_size < 512
        || !length.is_multiple_of(page_size as u64)
        || pages != u64::from(long(&header, 28)?)
        || long(&header, 52)? != 0
    {
        return Err(damaged("unexpected header"));
    }
    let mut walk = Walk {
        file,
        page_size,
        usable: page_size - usize::from(header[20]),
        used: vec![false; usize::try_from(pages).map_err(|_| damaged("too large"))? + 1],
        garbage: Vec::new(),
    };
    walk.free_list(long(&header, 32)?)?;
    let mut trees = vec![1];
    trees.extend(roots);
    while let Some(page) = trees.pop() {
        walk.tree_page(page, &mut trees)?;
    }
    // Page 0 does not exist. The one with the lock byte, at 1 GiB, is never used.
    let lock_page = (1 << 30) / page_size + 1;
    let unused = walk.used.iter().enumerate().skip(1);
    if unused
        .filter(|(page, used)| !**used && *page != lock_page)
        .count()
        > 0
    {
        return Err(damaged("a page belongs to nothing"));
    }
    let mut erased = 0;
    let zeros = vec![0; page_size];
    for range in walk.garbage {
        let length = range.end - range.start;
        file.write_all_at(&zeros[..length as usize], range.start)?;
        erased += length;
    }
    file.sync_all()?;
    Ok(erased)
}

impl Walk<'_> {
    /// Read a page that nothing else may use.
    fn take(&mut self, page: u32) -> io::Result<Vec<u8>> {
        match self.used.get_mut(page as usize) {
            Some(used) if page != 0 && !*used => *used = true,
            _ => return Err(damaged("a page is used twice or does not exist")),
        }
        let mut bytes = vec![0; self.page_size];
        self.file.read_exact_at(&mut bytes, self.offset(page))?;
        Ok(bytes)
    }

    fn offset(&self, page: u32) -> u64 {
        u64::from(page - 1) * self.page_size as u64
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
            if end > self.usable {
                return Err(damaged("the free list is too long"));
            }
            self.note(trunk, &bytes, end..self.usable);
            for index in 0..count {
                let leaf = long(&bytes, 8 + index * 4)?;
                let bytes = self.take(leaf)?;
                self.note(leaf, &bytes, 0..self.usable);
            }
            trunk = long(&bytes, 0)?;
        }
        Ok(())
    }

    fn tree_page(&mut self, page: u32, trees: &mut Vec<u32>) -> io::Result<()> {
        let bytes = self.take(page)?;
        let start = if page == 1 { HEADER_BYTES } else { 0 };
        let kind = bytes[start];
        let interior = matches!(kind, 0x02 | 0x05);
        if !interior && !matches!(kind, 0x0a | 0x0d) {
            return Err(damaged("a page of a tree has no known type"));
        }
        let count = short(&bytes, start + 3)?;
        let pointers = start + if interior { 12 } else { 8 };
        if interior {
            trees.push(long(&bytes, start + 8)?);
        }
        let mut live = vec![0..pointers + count * 2];
        for index in 0..count {
            let at = short(&bytes, pointers + index * 2)?;
            live.push(at..at + self.cell(&bytes, at, kind, trees)?);
        }
        // The engine finds its way through free blocks by their first four bytes.
        let mut block = short(&bytes, start + 1)?;
        while block != 0 {
            live.push(block..block + 4);
            let next = short(&bytes, block)?;
            if next != 0 && next <= block {
                return Err(damaged("the free blocks of a page go backwards"));
            }
            block = next;
        }
        live.sort_by_key(|range| range.start);
        let mut end = 0;
        for range in live {
            if range.start < end || range.end > self.usable {
                return Err(damaged("the cells of a page overlap"));
            }
            self.note(page, &bytes, end..range.start);
            end = range.end;
        }
        self.note(page, &bytes, end..self.usable);
        Ok(())
    }

    /// The size of the cell at `at`. Its children go to `trees`, the rest of its value is
    /// followed.
    fn cell(
        &mut self,
        bytes: &[u8],
        at: usize,
        kind: u8,
        trees: &mut Vec<u32>,
    ) -> io::Result<usize> {
        let mut size = 0;
        if matches!(kind, 0x02 | 0x05) {
            trees.push(long(bytes, at)?);
            size = 4;
        }
        if kind == 0x05 {
            return Ok(size + varint(bytes, at + size)?.1);
        }
        let (payload, taken) = varint(bytes, at + size)?;
        size += taken;
        if kind == 0x0d {
            size += varint(bytes, at + size)?.1;
        }
        let payload = usize::try_from(payload).map_err(|_| damaged("a value is too long"))?;
        let local = self.local(payload, kind == 0x0d);
        size += local;
        if local < payload {
            self.overflow(long(bytes, at + size)?, payload - local)?;
            size += 4;
        }
        // A cell never takes less, so that a free block fits where it was.
        Ok(size.max(4))
    }

    /// How much of a value is in the page of its row.
    fn local(&self, payload: usize, table: bool) -> usize {
        let most = if table {
            self.usable - 35
        } else {
            (self.usable - 12) * 64 / 255 - 23
        };
        if payload <= most {
            return payload;
        }
        let least = (self.usable - 12) * 32 / 255 - 23;
        let wanted = least + (payload - least) % (self.usable - 4);
        if wanted <= most { wanted } else { least }
    }

    fn overflow(&mut self, mut page: u32, mut left: usize) -> io::Result<()> {
        while left > 0 {
            let bytes = self.take(page)?;
            let here = left.min(self.usable - 4);
            self.note(page, &bytes, 4 + here..self.usable);
            left -= here;
            page = long(&bytes, 0)?;
        }
        if page != 0 {
            return Err(damaged("a value goes on after its end"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;
    use std::path::Path;

    async fn numbers(connection: &turso::Connection, sql: &str) -> Vec<i64> {
        let mut rows = connection.query(sql, ()).await.unwrap();
        let mut result = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            result.push(row.get(0).unwrap());
        }
        result
    }

    /// Change the database at `path` with `f`, close it, and give back its root pages.
    fn change(path: &Path, f: impl AsyncFnOnce(&turso::Connection)) -> Vec<u32> {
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
            let mut rows = connection
                .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
                .await
                .unwrap();
            assert_eq!(
                rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
                0
            );
            drop(rows);
            let roots = "SELECT rootpage FROM sqlite_schema WHERE rootpage<>0";
            let roots = numbers(&connection, roots).await;
            roots.into_iter().map(|root| root as u32).collect()
        })
    }
    fn open(path: &Path) -> File {
        File::options().read(true).write(true).open(path).unwrap()
    }

    /// Rows of every size come and go in a made-up order, the same in every run. After each
    /// round only the texts of rows that are still there may be in the file, and the engine
    /// must find it sound.
    #[test]
    fn nothing_of_a_deleted_row_is_left_and_the_rest_is_intact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("made-up.db");
        let mut state = 11_u64;
        let mut random = move |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        change(&path, async |it| {
            for sql in [
                "CREATE TABLE a(n INTEGER PRIMARY KEY, text TEXT, bytes BLOB)",
                "CREATE INDEX a_text ON a(text)",
                "CREATE TABLE b(name TEXT PRIMARY KEY, n INTEGER)",
            ] {
                it.execute(sql, ()).await.unwrap();
            }
        });
        let mut next = 0_i64;
        for round in 0..12 {
            let mut erased_any = false;
            let roots = change(&path, async |it| {
                it.execute("BEGIN", ()).await.unwrap();
                for _ in 0..60 {
                    next += 1;
                    let size = match random(5) {
                        0 => random(60_000),
                        1 | 2 => random(5000),
                        _ => random(100),
                    };
                    let text = format!("<{next}>").repeat(1 + random(40) as usize);
                    let bytes = format!("[{next}]")
                        .repeat(1 + size as usize / 5)
                        .into_bytes();
                    it.execute(
                        "INSERT INTO a VALUES(?1,?2,?3)",
                        turso::params![next, text.as_str(), bytes],
                    )
                    .await
                    .unwrap();
                    it.execute("INSERT INTO b VALUES(?1,?2)", turso::params![text, next])
                        .await
                        .unwrap();
                }
                let kept = random(3);
                for table in ["a", "b"] {
                    let sql = format!("DELETE FROM {table} WHERE (n*7+{round})%3>{kept}");
                    erased_any |= it.execute(&sql, ()).await.unwrap() > 0;
                }
                it.execute("COMMIT", ()).await.unwrap();
            });
            let erased = erase_free_space(&open(&path), &roots).unwrap();
            assert!(erased > 0 || !erased_any, "round {round}");
            assert_eq!(erase_free_space(&open(&path), &roots).unwrap(), 0);

            let mut living = Vec::new();
            change(&path, async |it| {
                living = numbers(it, "SELECT n FROM a").await;
                let bytes = numbers(it, "SELECT sum(length(bytes)) FROM a").await;
                assert!(bytes.len() == 1);
            });
            let file = std::fs::read(&path).unwrap();
            for (open, close) in [(b'<', b'>'), (b'[', b']')] {
                for part in file.split(|byte| *byte == open).skip(1) {
                    let Some(end) = part.iter().position(|byte| *byte == close) else {
                        continue;
                    };
                    // A number that a page boundary cuts is not one.
                    let Some(n) = std::str::from_utf8(&part[..end])
                        .ok()
                        .and_then(|it| it.parse::<i64>().ok())
                    else {
                        continue;
                    };
                    assert!(living.contains(&n), "round {round}: row {n} is left");
                }
            }
        }
    }

    #[test]
    fn a_file_that_is_not_understood_is_not_touched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("made-up.db");
        let roots = change(&path, async |it| {
            it.execute("CREATE TABLE a(n INTEGER PRIMARY KEY, bytes BLOB)", ())
                .await
                .unwrap();
            for n in 0..50 {
                it.execute("INSERT INTO a VALUES(?1,zeroblob(3000))", [n])
                    .await
                    .unwrap();
            }
            it.execute("DELETE FROM a WHERE n>20", ()).await.unwrap();
        });
        let good = std::fs::read(&path).unwrap();
        // Without the root of a table its pages belong to nothing.
        assert!(erase_free_space(&open(&path), &[]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), good);
        let page = (roots[0] as usize - 1) * 4096;
        for (at, value) in [
            (0, b'X'),
            (31, 0),
            (page, 7),
            (page + 8, 0xff),
            (page + 4, 0xff),
        ] {
            let mut bad = good.clone();
            bad[at] = value;
            std::fs::write(&path, &bad).unwrap();
            assert!(erase_free_space(&open(&path), &roots).is_err(), "byte {at}");
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
        std::fs::write(&path, &good[..good.len() - 100]).unwrap();
        assert!(erase_free_space(&open(&path), &roots).is_err());
    }
}
