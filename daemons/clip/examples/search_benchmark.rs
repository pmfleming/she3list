//! What a search and a copy cost in a full history: 100,000 made-up entries of about 200 MiB.
//!
//! `make DIR` writes the history into a new folder, `run DIR` measures with a copy of it.
//! So one history serves several builds. No folder is opened that `make` has not made.
use anyhow::{Context, Result, ensure};
use clip_daemon::{
    backend::EntryTarget,
    history_store::{HistoryStore, StorePolicy},
    model::HistoryQuery,
};
use futures_lite::future::block_on;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use turso::params;

const ENTRIES: u64 = 100_000;
const MADE_UP: &str = "made-up-history";
const WORDS: [&str; 12] = [
    "alpha", "bravo", "cargo", "Delta", "ember", "Fjord", "glyph", "haven", "ivory", "Jolly",
    "karma", "lemon",
];

/// Numbers that are the same in every run.
struct Random(u64);
impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }
    /// Most copies are a line, some a page, and few are more.
    fn size(&mut self) -> usize {
        let (from, to) = match self.below(1000) {
            0..700 => (20, 200),
            700..900 => (200, 2000),
            900..980 => (2000, 20_000),
            980..999 => (20_000, 64_000),
            _ => (66_000, 600_000),
        };
        (from + self.below(to - from)) as usize
    }
    fn text(&mut self, start: &str, size: usize) -> String {
        let mut text = start.to_owned();
        while text.len() < size {
            text += WORDS[self.below(12) as usize];
            text += &format!(" {} ", self.below(9973));
        }
        text
    }
}

fn policy() -> StorePolicy {
    StorePolicy {
        admission: true,
        max_entries: ENTRIES as u32,
        ..StorePolicy::default()
    }
}

fn make(directory: &Path) -> Result<()> {
    fs::create_dir(directory).context("the folder must be new")?;
    let path = directory.join("history.db");
    let store = HistoryStore::open(&path)?;
    store.apply_policy(policy())?;
    // The largest go in as the daemon stores them, the others in one large transaction,
    // or this would take minutes.
    let mut random = Random(88_172_645_463_325_252);
    let mut small = Vec::new();
    for n in 0..ENTRIES {
        let size = random.size();
        let text = random.text(&format!("entry{n}. "), size);
        if size > 65_000 {
            let bytes = if n % 2 == 0 {
                [b"\xff\xfe", text.as_bytes()].concat()
            } else {
                text.into_bytes()
            };
            store.insert("text/plain", &bytes)?;
        } else {
            small.push((n, text));
        }
    }
    store.shutdown()?;
    drop(store);
    block_on(async {
        let database = turso::Builder::new_local(path.to_str().context("UTF-8")?)
            .with_io(turso::IoBackend::Syscall)
            .build()
            .await?;
        let connection = database.connect()?;
        connection.execute("PRAGMA synchronous=OFF", ()).await?;
        connection.execute("BEGIN", ()).await?;
        // By their number, so that the large ones are in between.
        connection
            .execute(
                "UPDATE entries SET recency=recency+?1",
                [ENTRIES as i64 * 2],
            )
            .await?;
        for (n, text) in small {
            let (number, recency) = (n as i64 + 1_000_000, n as i64 + 1);
            let mut digest = vec![0_u8; 32];
            digest[..8].copy_from_slice(&n.to_be_bytes());
            let preview: String = text.chars().take(200).collect();
            connection.execute("INSERT INTO entries(n,id,revision,favorite,recency,mime,resolved_mime,byte_size,digest,preview,kind,searchable) VALUES(?1,?2,1,?3,?4,'text/plain','text/plain',?5,?6,?7,'Text',1)", params![number, format!("entry-made-up-{n}"), i64::from(n % 2000 == 0), recency, text.len() as i64, digest, preview]).await?;
            connection
                .execute(
                    "INSERT INTO payloads(n,bytes) VALUES(?1,?2)",
                    params![number, text.into_bytes()],
                )
                .await?;
        }
        connection
            .execute("UPDATE store_meta SET sequence=?1", [ENTRIES as i64 * 4])
            .await?;
        connection.execute("COMMIT", ()).await?;
        let mut rows = connection
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await?;
        while rows.next().await?.is_some() {}
        anyhow::Ok(())
    })?;
    fs::write(directory.join(MADE_UP), "")?;
    Ok(())
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}
fn memory() -> String {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of = |name: &str| -> u64 {
        let line = status.lines().find_map(|it| it.strip_prefix(name));
        let number = line.and_then(|it| it.split_whitespace().next());
        number.and_then(|it| it.parse().ok()).unwrap_or(0) / 1024
    };
    format!("{} MiB now, {} MiB at most", of("VmRSS:"), of("VmHWM:"))
}
/// Median, 95 of 100, and the slowest.
fn spread(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |percent: usize| milliseconds(times[(times.len() - 1) * percent / 100]);
    println!(
        "{name}: median {:.1} ms, p95 {:.1} ms, slowest {:.1} ms",
        at(50),
        at(95),
        at(100)
    );
}

fn run(made: &Path) -> Result<()> {
    ensure!(made.join(MADE_UP).exists(), "not a folder that `make` made");
    let directory = tempfile::tempdir_in(made.parent().context("a parent")?)?;
    let path = directory.path().join("history.db");
    fs::copy(made.join("history.db"), &path)?;
    let contents = directory.path().join("history.db-contents");
    fs::create_dir(&contents)?;
    for file in fs::read_dir(made.join("history.db-contents"))? {
        let file = file?;
        fs::copy(file.path(), contents.join(file.file_name()))?;
    }
    println!(
        "{} build",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    let start = Instant::now();
    let store = HistoryStore::open(&path)?;
    println!("open: {:.0} ms", milliseconds(start.elapsed()));
    store.apply_policy(policy())?;
    println!("memory without a search: {}", memory());

    let browse = HistoryQuery {
        query: String::new(),
        generation: 0,
        offset: 0,
        limit: 100,
        collapse_self_echoes: true,
    };
    let start = Instant::now();
    ensure!(store.query(browse)?.total == ENTRIES as usize);
    println!(
        "first page without a text: {:.1} ms",
        milliseconds(start.elapsed())
    );

    // What is in many entries, in a few, in the oldest one, in none, and then as it is typed.
    for text in [
        "haven",
        "fjord 777 ",
        "entry2.",
        "nowhere",
        "g",
        "gl",
        "gly",
        "glyp",
        "glyph 1234",
    ] {
        let start = Instant::now();
        let search = store.search(text, true)?;
        block_on(search.found(100));
        let page = store.search_page(&search, 0, 100)?.context("a page")?;
        let first = start.elapsed();
        block_on(search.found(usize::MAX));
        let all = store.search_page(&search, 0, 100)?.context("a page")?;
        println!(
            "search {text:?}: first page of {} after {:.0} ms, all {} after {:.0} ms",
            page.entries.len(),
            milliseconds(first),
            all.found,
            milliseconds(start.elapsed())
        );
    }
    println!("memory after the searches: {}", memory());

    // Every copy takes the place of the oldest entry.
    let mut random = Random(4711);
    let mut copies = |name: &str, size: usize, count: usize| -> Result<()> {
        let mut times = Vec::new();
        for n in 0..count {
            let text = random.text(&format!("copy {name} {n} "), size);
            let start = Instant::now();
            store.insert("text/plain", text.as_bytes())?;
            times.push(start.elapsed());
        }
        spread(&format!("copy of {size} bytes {name}"), times);
        Ok(())
    };
    for size in [1000, 16_000, 65_000, 70_000] {
        copies("alone", size, 60)?;
    }
    let search = store.search("nothing has this", true)?;
    copies("during a search", 1000, 40)?;
    drop(search);

    let page = store.query(HistoryQuery {
        query: String::new(),
        generation: 0,
        offset: 100,
        limit: 5,
        collapse_self_echoes: true,
    })?;
    let (mut answers, mut waits, mut slowest) = (Vec::new(), Vec::new(), Vec::new());
    for entry in page.entries {
        let start = Instant::now();
        store.remove_many(&[EntryTarget {
            opaque_id: entry.id,
            expected_revision: entry.revision,
        }])?;
        answers.push(start.elapsed());
        // Someone else asks for something all the time. The one that comes in the middle of
        // the erasing waits for its end.
        let mut longest = Duration::ZERO;
        loop {
            let asked = Instant::now();
            let waiting = store.erasures()?.waiting;
            longest = longest.max(asked.elapsed());
            if !waiting {
                break;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        waits.push(start.elapsed());
        slowest.push(longest);
    }
    ensure!(store.erasures()?.refused == 0, "something was not erased");
    spread("deletion of one entry, its answer", answers);
    spread("deletion of one entry, until its bytes are gone", waits);
    spread("longest wait of another question meanwhile", slowest);
    let start = Instant::now();
    store.wipe()?;
    println!("wipe: {:.0} ms", milliseconds(start.elapsed()));
    println!("memory at the end: {}", memory());
    store.shutdown()?;
    Ok(())
}

fn main() -> Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["make", directory] => make(Path::new(directory)),
        ["run", directory] => run(Path::new(directory)),
        _ => anyhow::bail!("use: make DIR, then run DIR"),
    }
}
