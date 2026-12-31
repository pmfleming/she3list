//! Search through the whole history in the background.
//!
//! A search has a thread of its own, which asks the storage thread for a few entries at a
//! time and looks through them itself, so that a copy never waits for a search. It passes
//! the entries in the order in which a page shows them: what it found so far is always the
//! beginning of the answer, and the first page is ready long before the end. Dropping the
//! last [`Search`] stops it.
//!
//! When the history changes, the search begins again, as a page must show one state of it.
//! It remembers which entries it has already looked through, so only the new ones are read.
use super::{HistoryStore, Inner, contents::Contents, database::Passed};
use crate::{
    backend::{BackendError, BackendErrorKind, BackendResult, invalid_data, operation_error},
    model::SearchPage,
};
use regex::bytes::{Regex, RegexBuilder};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{ErrorKind, Read},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    thread,
};
use tokio::sync::watch;

/// How many entries the storage thread lists in one go.
const LISTED: usize = 256;
/// How many searches leave something behind for the next one, besides those still wanted.
const REMEMBERED: usize = 3;
/// How many searches run at once. A caller has one, and for a moment those that it gave up
/// while it was typing.
const MOST: usize = 8;
const CHUNK_BYTES: usize = 1024 * 1024;

/// A running or finished search. Clones are the same search.
#[derive(Clone)]
pub struct Search {
    shared: Arc<Shared>,
    /// How the history was when it was asked for. An answer from before that is none.
    since: u64,
}

struct Shared {
    collapse: bool,
    progress: watch::Sender<Progress>,
}

#[derive(Default)]
struct Progress {
    revision: u64,
    /// The entries that match, in the order of the pages.
    found: Vec<i64>,
    searched: usize,
    total: usize,
    complete: bool,
    failed: Option<(BackendErrorKind, String)>,
}

/// Which entries have the text: by number, with the revision for which it is true.
struct Verdicts {
    text: String,
    entries: Mutex<HashMap<i64, (u64, bool)>>,
}

/// What earlier searches found out. The last one is the newest.
#[derive(Default)]
pub(super) struct Recent(VecDeque<Remembered>);

struct Remembered {
    verdicts: Arc<Verdicts>,
    search: Weak<Shared>,
    /// Keeps a finished search for its next pages.
    finished: Option<Arc<Shared>>,
}

impl Recent {
    /// The search for `text`, unless it was finished before the last change.
    fn alive(&self, text: &str, collapse: bool, revision: u64) -> Option<Search> {
        self.0
            .iter()
            .filter(|it| it.verdicts.text == text)
            .filter_map(|it| it.search.upgrade())
            .find(|it| {
                let progress = it.progress.borrow();
                it.collapse == collapse
                    && progress.failed.is_none()
                    && !(progress.complete && progress.revision != revision)
            })
            .map(|shared| Search {
                shared,
                since: revision,
            })
    }

    /// Forget the oldest one that nobody comes back for, or else its caller would begin a
    /// new search with every question.
    fn make_room(&mut self) {
        while self.0.len() >= REMEMBERED {
            let unwanted =
                |it: &Remembered| it.search.strong_count() == usize::from(it.finished.is_some());
            match self.0.iter().position(unwanted) {
                Some(index) => drop(self.0.remove(index)),
                None if self.0.len() >= MOST => drop(self.0.pop_front()),
                None => break,
            }
        }
    }

    /// What is known for `text` before it begins. An entry without a part of the text does
    /// not have the whole text either, so every further letter has less to look through.
    fn known(&self, text: &str) -> HashMap<i64, (u64, bool)> {
        let of = |it: &Remembered| it.verdicts.entries().clone();
        if let Some(same) = self.0.iter().rev().find(|it| it.verdicts.text == text) {
            return of(same);
        }
        let parts = self
            .0
            .iter()
            .filter(|it| rules_out(&it.verdicts.text, text));
        let mut known = parts
            .max_by_key(|it| it.verdicts.entries().len())
            .map(of)
            .unwrap_or_default();
        known.retain(|_, (_, has)| !*has);
        known
    }
}

impl Verdicts {
    fn entries(&self) -> MutexGuard<'_, HashMap<i64, (u64, bool)>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl HistoryStore {
    /// Begin a search for `text`, or join the one that runs or is still valid.
    pub fn search(&self, text: &str, collapse_self_echoes: bool) -> BackendResult<Search> {
        let text = searched_text(text)?;
        if text.is_empty() {
            return Err(invalid_data("Search needs a text"));
        }
        let revision = self.revision()?;
        self.begin(text, collapse_self_echoes, revision)
    }

    /// Begin it, as the history was at `revision` a moment ago.
    fn begin(
        &self,
        text: &str,
        collapse_self_echoes: bool,
        revision: u64,
    ) -> BackendResult<Search> {
        let mut recent = self.recent();
        if let Some(search) = recent.alive(text, collapse_self_echoes, revision) {
            return Ok(search);
        }
        if Arc::strong_count(&self.inner.searching) > MOST {
            return Err(BackendError::new(
                BackendErrorKind::Busy,
                "Too many clipboard searches at once; ask again in a moment",
            ));
        }
        let finder = Finder::new(text)?;
        let verdicts = Arc::new(Verdicts {
            text: text.to_owned(),
            entries: Mutex::new(recent.known(text)),
        });
        let shared = Arc::new(Shared {
            collapse: collapse_self_echoes,
            progress: watch::Sender::default(),
        });
        let run = Run {
            store: Arc::downgrade(&self.inner),
            search: Arc::downgrade(&shared),
            contents: self.inner.contents.clone(),
            verdicts: verdicts.clone(),
            collapse: collapse_self_echoes,
            finder,
            _place: self.inner.searching.clone(),
        };
        recent.0.retain(|it| it.verdicts.text != text);
        recent.make_room();
        recent.0.push_back(Remembered {
            verdicts,
            search: Arc::downgrade(&shared),
            finished: None,
        });
        drop(recent);
        thread::Builder::new()
            .name("clipboard-search".into())
            .spawn(move || run.run_to_end())
            .map_err(operation_error)?;
        Ok(Search {
            shared,
            since: revision,
        })
    }

    /// The entries `offset..offset + limit` that `search` has found so far. `None` if the
    /// history has changed since; [`Self::search`] then has the next state of it.
    pub fn search_page(
        &self,
        search: &Search,
        offset: usize,
        limit: usize,
    ) -> BackendResult<Option<SearchPage>> {
        let limit = limit.min(crate::backend::MAX_QUERY_LIMIT);
        let collapse = search.shared.collapse;
        let (mut page, numbers) = {
            let progress = search.shared.progress.borrow();
            if let Some((kind, message)) = &progress.failed {
                return Err(BackendError::new(*kind, message.clone()));
            }
            let end = progress.found.len().min(offset.saturating_add(limit));
            let page = SearchPage {
                revision: progress.revision,
                entries: Vec::new(),
                current: None,
                found: progress.found.len(),
                searched: progress.searched,
                entries_total: progress.total,
                complete: progress.complete,
            };
            let numbers = progress.found.get(offset..end).unwrap_or_default().to_vec();
            (page, numbers)
        };
        self.call(move |db| {
            if db.revision()? != page.revision {
                return Ok(None);
            }
            (page.entries, page.current) = db.found(&numbers, collapse)?;
            Ok(Some(page))
        })
    }

    pub(super) fn forget_searches(&self) {
        self.recent().0.clear();
    }

    fn recent(&self) -> MutexGuard<'_, Recent> {
        let recent = self.inner.recent.lock();
        recent.unwrap_or_else(PoisonError::into_inner)
    }
}

impl Search {
    #[cfg(test)]
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }

    /// Wait until the search is over or has found `count` entries in the history as it was
    /// when it was asked for, or later.
    pub async fn found(&self, count: usize) {
        let mut progress = self.shared.progress.subscribe();
        let enough = |it: &Progress| it.revision >= self.since && it.found.len() >= count;
        // The sender cannot go away while `self` is here.
        let _ = progress
            .wait_for(|it| it.complete || it.failed.is_some() || enough(it))
            .await;
    }
}

/// The text to look for: blanks around it are not part of it.
pub(crate) fn searched_text(query: &str) -> BackendResult<&str> {
    if query.len() > crate::backend::MAX_QUERY_BYTES {
        return Err(invalid_data("Search query is too long"));
    }
    Ok(query.trim())
}

/// Why a pass through the history ended early.
enum Stopped {
    /// Nobody wants the answer any more, or the store is gone.
    Unwanted,
    /// The history is not the one the pass began with.
    Changed,
    Failed(BackendError),
}
impl From<BackendError> for Stopped {
    fn from(error: BackendError) -> Self {
        Self::Failed(error)
    }
}

/// The thread of a search. It holds nothing that keeps the search or the store alive.
struct Run {
    store: Weak<Inner>,
    search: Weak<Shared>,
    contents: Contents,
    verdicts: Arc<Verdicts>,
    collapse: bool,
    finder: Finder,
    /// One of [`MOST`].
    _place: Arc<()>,
}

impl Drop for Run {
    /// Nobody may wait for a thread that is no more.
    fn drop(&mut self) {
        if let Some(search) = self.search.upgrade()
            && !search.progress.borrow().complete
        {
            search.progress.send_modify(|it| {
                it.failed.get_or_insert((
                    BackendErrorKind::OperationFailed,
                    "Clipboard search stopped".into(),
                ));
            });
        }
    }
}

impl Run {
    fn run_to_end(self) {
        loop {
            match self.pass() {
                Err(Stopped::Changed) => {}
                Ok(()) | Err(Stopped::Unwanted) => return,
                Err(Stopped::Failed(error)) => {
                    let failed = Some((error.kind, error.to_string()));
                    let _ = self.report(|it| it.failed = failed);
                    return;
                }
            }
        }
    }

    /// Look through the whole history once.
    fn pass(&self) -> Result<(), Stopped> {
        let collapse = self.collapse;
        let (revision, total) =
            self.ask(None, move |db| Ok((db.revision()?, db.shown(collapse)?)))?;
        self.report(|it| {
            *it = Progress {
                revision,
                total,
                ..Progress::default()
            }
        })?;
        // Not without end, when entries come and go for days.
        if self.verdicts.entries().len() > 2 * total + LISTED {
            self.verdicts.entries().clear();
        }
        for favorite in [true, false] {
            let mut recency = i64::MAX;
            loop {
                let listed = self.ask(Some(revision), move |db| {
                    db.pass(favorite, recency, collapse, LISTED)
                })?;
                let Some(last) = listed.last() else { break };
                recency = last.recency;
                self.look_through(revision, &listed)?;
            }
        }
        self.report(|it| it.complete = true)?;
        self.keep();
        Ok(())
    }

    fn look_through(&self, revision: u64, listed: &[Passed]) -> Result<(), Stopped> {
        let known: Vec<Option<bool>> = {
            let verdicts = self.verdicts.entries();
            let known = |it: &Passed| match verdicts.get(&it.n) {
                _ if !it.searchable => Some(false),
                Some((revision, has)) if *revision == it.revision => Some(*has),
                _ => None,
            };
            listed.iter().map(known).collect()
        };
        let mut texts = VecDeque::new();
        let mut found = Vec::new();
        let mut searched = 0;
        for (index, entry) in listed.iter().enumerate() {
            let has = match (known[index], &entry.file) {
                (Some(has), _) => has,
                (None, Some(file)) => {
                    self.advance(&mut found, &mut searched)?;
                    match self.contents.read(file, entry.size) {
                        Ok(file) => self.in_file(file)?,
                        Err(error) => {
                            // It may just have been deleted. If not, the next start will.
                            self.ask(Some(revision), |_| Ok(()))?;
                            tracing::warn!(%error, "A clipboard entry cannot be searched");
                            false
                        }
                    }
                }
                (None, None) => {
                    if texts.is_empty() {
                        self.advance(&mut found, &mut searched)?;
                        let wanted: Vec<_> = (index..listed.len())
                            .filter(|it| known[*it].is_none() && listed[*it].file.is_none())
                            .map(|it| (listed[it].n, listed[it].size))
                            .collect();
                        texts = self.ask(Some(revision), move |db| db.texts(&wanted))?;
                    }
                    let text = texts
                        .pop_front()
                        .ok_or_else(|| operation_error("The history gave no content to search"))?;
                    self.finder.is_in(&text)
                }
            };
            if known[index].is_none() {
                let verdict = (entry.revision, has);
                self.verdicts.entries().insert(entry.n, verdict);
            }
            if has {
                found.push(entry.n);
            }
            searched += 1;
        }
        self.advance(&mut found, &mut searched)
    }

    /// Whether the text is in a file, which is not read at once: it may have 64 MiB.
    fn in_file(&self, mut file: File) -> Result<bool, Stopped> {
        let mut buffer = vec![0; CHUNK_BYTES + self.finder.longest];
        let mut kept = 0;
        loop {
            if self.search.strong_count() == 0 {
                return Err(Stopped::Unwanted);
            }
            let read = match file.read(&mut buffer[kept..]) {
                Ok(0) => return Ok(false),
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(operation_error(error).into()),
            };
            let end = kept + read;
            if self.finder.is_in(&buffer[..end]) {
                return Ok(true);
            }
            // The text may begin here and end in what comes next.
            kept = end.min(self.finder.longest);
            buffer.copy_within(end - kept..end, 0);
        }
    }

    /// Run `f` on the storage thread, if the history is still at `revision`.
    fn ask<T: Send + 'static>(
        &self,
        revision: Option<u64>,
        f: impl FnOnce(&mut super::database::Database) -> BackendResult<T> + Send + 'static,
    ) -> Result<T, Stopped> {
        if self.search.strong_count() == 0 {
            return Err(Stopped::Unwanted);
        }
        let inner = self.store.upgrade().ok_or(Stopped::Unwanted)?;
        let answer = HistoryStore { inner }.call_patiently(move |db| {
            if revision.is_some_and(|revision| db.revision().ok() != Some(revision)) {
                return Ok(None);
            }
            f(db).map(Some)
        })?;
        answer.ok_or(Stopped::Changed)
    }

    fn advance(&self, found: &mut Vec<i64>, searched: &mut usize) -> Result<(), Stopped> {
        if *searched == 0 {
            return Ok(());
        }
        self.report(|it| {
            it.found.append(found);
            it.searched += std::mem::take(searched);
        })
    }

    fn report(&self, change: impl FnOnce(&mut Progress)) -> Result<(), Stopped> {
        let search = self.search.upgrade().ok_or(Stopped::Unwanted)?;
        search.progress.send_modify(change);
        Ok(())
    }

    /// Keep the finished search a while for its next pages.
    fn keep(&self) {
        let (Some(inner), Some(search)) = (self.store.upgrade(), self.search.upgrade()) else {
            return;
        };
        for it in &mut (HistoryStore { inner }).recent().0 {
            if Arc::ptr_eq(&it.verdicts, &self.verdicts) {
                it.finished = Some(search.clone());
            }
        }
    }
}

/// Whether an entry without `part` cannot have `whole` either. Not so for the second half of
/// the one letter that is two in lower case: `İ` has an `i` with a dot above, but not a dot
/// above alone, see [`Finder::new`].
fn rules_out(part: &str, whole: &str) -> bool {
    !part.starts_with('\u{307}') && whole.contains(part)
}

/// Finds a text whatever the case of its letters is.
struct Finder {
    regex: Regex,
    /// No match is longer, in bytes.
    longest: usize,
}
impl Finder {
    /// Upper and lower case are the same by the simple case folding of Unicode, which
    /// compares letter by letter: `Σ`, `σ` and `ς` are one letter, and so are `ß` and `ẞ`,
    /// but `ß` is not `ss`, and `é` is not `e`.
    ///
    /// `İ` is the one letter that becomes two in lower case, an `i` and a dot above. It is
    /// found by these two, and by an `i` at the end, which may be the first of them.
    fn new(text: &str) -> BackendResult<Self> {
        let text = text
            .replace('İ', "i\u{307}")
            .replace("I\u{307}", "i\u{307}");
        let mut pattern = regex::escape(&text).replace("i\u{307}", "(?:i\u{307}|İ)");
        if pattern.ends_with(['i', 'I']) {
            pattern.truncate(pattern.len() - 1);
            pattern.push_str("[iİ]");
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(true)
            .size_limit(64 * 1024 * 1024)
            .build()
            .map_err(operation_error)?;
        Ok(Self {
            regex,
            longest: text.chars().count() * 4,
        })
    }

    fn is_in(&self, bytes: &[u8]) -> bool {
        self.regex.is_match(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history_store::{StorePolicy, contents::INLINE_BYTES},
        model::HistoryQuery,
    };
    use futures_lite::future::block_on;
    use std::time::{Duration, Instant};

    fn store() -> (tempfile::TempDir, HistoryStore) {
        let directory = tempfile::tempdir().unwrap();
        let store = HistoryStore::open(&directory.path().join("history.db")).unwrap();
        let policy = StorePolicy {
            admission: true,
            ..StorePolicy::default()
        };
        store.apply_policy(policy).unwrap();
        (directory, store)
    }
    fn page(store: &HistoryStore, text: &str) -> (usize, Vec<String>) {
        let page = store.query(HistoryQuery {
            query: text.into(),
            generation: 0,
            offset: 0,
            limit: 200,
            collapse_self_echoes: false,
        });
        let page = page.unwrap();
        (
            page.total,
            page.entries.into_iter().map(|it| it.preview).collect(),
        )
    }
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}");
            thread::sleep(Duration::from_millis(1));
        }
    }
    /// Keeps the storage thread busy until it is dropped.
    fn hold(store: &HistoryStore) -> std::sync::mpsc::Sender<()> {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (entered, begun) = std::sync::mpsc::channel();
        let store = store.clone();
        thread::spawn(move || {
            let _ = store.call(move |_| {
                entered.send(()).unwrap();
                let _ = wait.recv();
                Ok(())
            });
        });
        begun.recv().unwrap();
        release
    }

    /// Every search says what looking at all contents would say, also while the history
    /// changes between them and with what the searches before found out.
    #[test]
    fn a_search_agrees_with_looking_at_everything() {
        let (_directory, store) = store();
        let words = ["Apfel", "birne", "KIRSCHE", "ÄPFEL", "straße", "日本", "pf"];
        let mut contents = Vec::new();
        for n in 0..60_usize {
            let mut text = format!("{n} {} {}", words[n % 7], words[n * n % 5]);
            if n % 9 == 0 {
                text += &" fill".repeat(INLINE_BYTES / 5);
                text += words[n % 4];
            }
            let entry = store.insert("text/plain", text.as_bytes()).unwrap();
            if n % 13 == 0 {
                store.favorite(&entry.id, entry.revision, true).unwrap();
            }
            contents.push((n % 13 == 0, entry.preview, text.to_lowercase()));
        }
        let expected = |contents: &[(bool, String, String)], text: &str| {
            let text = text.to_lowercase();
            let of = |pinned: bool| contents.iter().rev().filter(move |it| it.0 == pinned);
            let found: Vec<_> = of(true)
                .chain(of(false))
                .filter(|it| it.2.contains(&text))
                .map(|it| it.1.clone())
                .collect();
            (found.len(), found)
        };
        for text in [
            "p", "pf", "pfe", "pfel", "Pfel k", "RSCH", "Ä", "ß", "日", "5", "fill", "none",
        ] {
            assert_eq!(page(&store, text), expected(&contents, text), "{text}");
        }
        for n in 0..5 {
            let text = format!("later {n} pf");
            let entry = store.insert("text/plain", text.as_bytes()).unwrap();
            contents.push((false, entry.preview, text));
            for text in ["pf", "later", "fill", "pfel"] {
                assert_eq!(page(&store, text), expected(&contents, text), "{text}");
            }
        }
    }

    #[test]
    fn a_text_across_the_parts_of_a_file_is_found() {
        let (_directory, store) = store();
        for (n, before) in [CHUNK_BYTES - 3, CHUNK_BYTES, 2 * CHUNK_BYTES + 5]
            .into_iter()
            .enumerate()
        {
            let content = [
                &vec![b'.'; before][..],
                format!("NÄDEL{n}").as_bytes(),
                b"...",
            ]
            .concat();
            store.insert("text/plain", &content).unwrap();
            for text in [format!("nädel{n}"), format!("del{n}..."), "..nä".to_owned()] {
                assert!(page(&store, &text).0 > 0, "{text}");
            }
            assert_eq!(page(&store, &format!("nädel{n}")).0, 1);
        }
        assert_eq!(page(&store, "nädel9").0, 0);
    }

    #[test]
    fn the_first_page_is_there_before_the_search_is_over() {
        let (_directory, store) = store();
        for n in 0..3 * LISTED {
            store
                .insert("text/plain", format!("made-up {n}").as_bytes())
                .unwrap();
        }
        let search = store.search("made-up", false).unwrap();
        block_on(search.found(1));
        let first = store.search_page(&search, 0, 10).unwrap().unwrap();
        assert_eq!(first.entries.len(), 10);
        assert_eq!(
            first.entries[0].preview,
            format!("made-up {}", 3 * LISTED - 1)
        );
        assert!(first.found >= 10 && first.found <= first.searched);
        assert_eq!(first.entries_total, 3 * LISTED);
        block_on(search.found(usize::MAX));
        let all = store.search_page(&search, 0, 10).unwrap().unwrap();
        assert!(all.complete);
        assert_eq!((all.found, all.searched), (3 * LISTED, 3 * LISTED));
        assert_eq!(all.entries, first.entries);
        // The same search again is the one that is finished.
        let again = store.search(" made-up ", false).unwrap();
        assert!(Arc::ptr_eq(&again.shared, &search.shared));
    }

    #[test]
    fn a_dropped_search_stops_and_what_it_knows_is_kept() {
        let (_directory, store) = store();
        for n in 0..3 * LISTED {
            store
                .insert("text/plain", format!("made-up {n}").as_bytes())
                .unwrap();
        }
        let mut looked_through = 0;
        // Until one is caught that has a whole list still before it.
        until("a search is caught in the middle", || {
            store.forget_searches();
            let search = store.search("made", false).unwrap();
            block_on(search.found(1));
            let busy = hold(&store);
            looked_through = search.shared.progress.borrow().searched;
            drop(search);
            drop(busy);
            looked_through < 2 * LISTED
        });
        let recent = || store.recent();
        until("the thread has gone", || {
            Arc::strong_count(&recent().0[0].verdicts) == 1
        });
        let known = recent().0[0].verdicts.entries().len();
        assert!(known >= looked_through && known > 0);
        assert!(known < 3 * LISTED, "it did not go on to the end");
        assert_eq!(page(&store, "made").0, 3 * LISTED);
    }

    /// What was found in a history that has changed since fills no page. Whoever waits for
    /// one has to wait until the search has begun again, or would ask in a circle.
    #[test]
    fn nobody_is_woken_by_what_an_older_history_had() {
        let (_directory, store) = store();
        for n in 0..3 * LISTED {
            store
                .insert("text/plain", format!("made-up {n}").as_bytes())
                .unwrap();
        }
        let mut waited = false;
        // Until a running search is joined before it has seen the change.
        until("a search is caught in the middle", || {
            store.forget_searches();
            let running = store.search("made", false).unwrap();
            block_on(running.found(1));
            let busy = hold(&store);
            let revision = running.shared.progress.borrow().revision;
            let joined = store.begin("made", false, revision + 1).unwrap();
            let woken = block_on(futures_lite::future::poll_once(joined.found(1))).is_some();
            // Then it was not over before either.
            if !running.shared.progress.borrow().complete {
                assert!(Arc::ptr_eq(&joined.shared, &running.shared));
                assert!(!woken, "there is no page to be had yet");
                waited = true;
            }
            drop(busy);
            waited
        });
        // And it is woken when there is one.
        store.insert("text/plain", b"made-up newest").unwrap();
        let search = store.search("made", false).unwrap();
        block_on(search.found(1));
        let page = store.search_page(&search, 0, 1).unwrap().unwrap();
        assert_eq!(page.entries[0].preview, "made-up newest");
    }

    #[test]
    fn only_so_many_searches_run_at_once() {
        let (_directory, store) = store();
        store.insert("text/plain", b"made-up").unwrap();
        let revision = store.revision().unwrap();
        let busy = hold(&store);
        let begin = |n: usize| store.begin(&format!("made-up {n}"), false, revision);
        let mut running: Vec<_> = (0..MOST).map(|n| begin(n).unwrap()).collect();
        let refused = begin(MOST).err().expect("there is no end of threads");
        assert_eq!(refused.kind, BackendErrorKind::Busy);
        // The same text again is no other search.
        assert!(begin(1).unwrap().is(&running[1]));
        // Nobody wants the first one any more, and its place is free as soon as it notices.
        drop(running.remove(0));
        drop(busy);
        until("a place is free", || begin(MOST).is_ok());
        store.shutdown().unwrap();
    }

    #[test]
    fn a_change_begins_a_running_search_again() {
        let (_directory, store) = store();
        for n in 0..LISTED + 50 {
            store
                .insert("text/plain", format!("made-up {n}").as_bytes())
                .unwrap();
        }
        let search = store.search("made-up", false).unwrap();
        store.insert("text/plain", b"made-up newest").unwrap();
        block_on(search.found(usize::MAX));
        let found = store.search_page(&search, 0, 1).unwrap().unwrap();
        assert_eq!(found.found, LISTED + 51);
        assert_eq!(found.entries[0].preview, "made-up newest");
        assert_eq!(found.revision, store.revision().unwrap());
        // A finished one does not begin again: its pages end, and the next search is new.
        store.insert("text/plain", b"made-up again").unwrap();
        assert!(store.search_page(&search, 0, 1).unwrap().is_none());
        assert_eq!(page(&store, "made-up").0, LISTED + 52);
    }

    /// A search that has a whole list still before it, and the storage thread kept busy, so
    /// that it cannot go on.
    fn caught(store: &HistoryStore) -> (Search, std::sync::mpsc::Sender<()>) {
        let mut caught = None;
        until("a search is caught in the middle", || {
            store.forget_searches();
            let search = store.search("made-up", false).unwrap();
            block_on(search.found(1));
            let busy = hold(store);
            if search.shared.progress.borrow().searched < 2 * LISTED {
                caught = Some((search, busy));
            }
            caught.is_some()
        });
        caught.unwrap()
    }
    #[test]
    fn a_wipe_and_the_end_of_the_store_end_every_search() {
        let (_directory, store) = store();
        let fill = || {
            for n in 0..3 * LISTED {
                let text = format!("made-up {n}");
                store.insert("text/plain", text.as_bytes()).unwrap();
            }
        };
        fill();
        let (search, busy) = caught(&store);
        let known = Arc::downgrade(&store.recent().0[0].verdicts);
        let wiping = store.clone();
        let wipe = thread::spawn(move || wiping.wipe());
        until("the wipe has begun", || store.recent().0.is_empty());
        // Only the thread still has the text and what it has found out.
        assert_eq!(known.strong_count(), 1);
        drop(busy);
        wipe.join().unwrap().unwrap();
        until("the thread has gone", || known.strong_count() == 0);
        assert!(store.recent().0.is_empty());
        let left = store.search_page(&search, 0, 10).unwrap().unwrap();
        assert_eq!((left.found, left.complete, left.entries), (0, true, vec![]));

        fill();
        let (search, busy) = caught(&store);
        let known = store.recent().0[0].verdicts.clone();
        let ending = store.clone();
        let end = thread::spawn(move || ending.shutdown());
        until("the end has begun", || {
            store.inner.submission.lock().unwrap().sender.is_none()
        });
        drop(busy);
        end.join().unwrap().unwrap();
        // Whoever waits for it is told, and the thread is gone.
        block_on(search.found(usize::MAX));
        assert!(!search.shared.progress.borrow().complete);
        assert!(store.search_page(&search, 0, 10).is_err());
        until("the thread has gone", || Arc::strong_count(&known) == 2);
        assert!(store.search("else", false).is_err());
    }

    /// The storage thread may still have work before the wipe when somebody searches.
    #[test]
    fn a_search_that_begins_during_a_wipe_is_forgotten_with_it() {
        let (_directory, store) = store();
        store.insert("text/plain", b"made-up").unwrap();
        assert_eq!(page(&store, "made").0, 1);
        let revision = store.revision().unwrap();
        let release = hold(&store);
        let wiping = store.clone();
        let wipe = thread::spawn(move || wiping.wipe());
        until("the wipe has begun", || store.recent().0.is_empty());
        let _search = store.begin("made-up", false, revision).unwrap();
        drop(release);
        wipe.join().unwrap().unwrap();
        assert!(store.recent().0.is_empty());
        store.shutdown().unwrap();
    }
    /// Whatever [`rules_out`] says must be so. These letters are the ones that are not
    /// compared one by one, and two that are.
    #[test]
    fn an_entry_without_a_part_of_the_text_has_not_the_whole_text() {
        let mut texts = vec![String::new()];
        for (from, to) in [(0, 1), (1, 7), (7, 43), (43, 259)] {
            for n in from..to {
                for letter in ['i', 'I', 'İ', '\u{307}', 's', 'ſ'] {
                    texts.push(format!("{}{letter}", texts[n]));
                }
            }
        }
        let texts: std::collections::BTreeSet<_> = texts.into_iter().skip(1).collect();
        assert_eq!(texts.len(), 6 + 36 + 216 + 1296);
        let short: Vec<_> = texts.iter().filter(|it| it.chars().count() < 4).collect();
        let found: HashMap<_, Vec<_>> = short
            .iter()
            .map(|text| {
                let finder = Finder::new(text).unwrap();
                let has = texts.iter().map(|it| finder.is_in(it.as_bytes()));
                (text.as_str(), has.collect())
            })
            .collect();
        let mut used = 0;
        for whole in &short {
            for part in &short {
                if rules_out(part, whole) {
                    used += 1;
                    let pairs = found[whole.as_str()].iter().zip(&found[part.as_str()]);
                    let wrong = pairs
                        .zip(&texts)
                        .find(|((whole, part), _)| **whole && !**part);
                    assert!(wrong.is_none(), "{whole:?} without {part:?}: {wrong:?}");
                }
            }
        }
        assert!(used > 500, "{used}");
    }
    #[test]
    fn a_dot_above_that_was_searched_before_hides_no_entry() {
        let (_directory, store) = store();
        store.insert("text/plain", "İSTANBUL".as_bytes()).unwrap();
        assert_eq!(page(&store, "\u{307}s").0, 0);
        assert_eq!(page(&store, "i\u{307}s").0, 1);
    }

    #[test]
    fn the_case_of_letters_does_not_matter_and_everything_else_does() {
        for (text, content, has) in [
            ("hello", "Say HELLO!", true),
            ("ell", "hello", true),
            ("ΣΟΦΟΣ", "ο σοφος.", true),
            ("σοφοσ", "ΣΟΦΟΣΤΟΣ", true),
            ("straße", "STRAẞE", true),
            ("strasse", "Straße", false),
            ("ЖУК", "жук", true),
            ("cafe", "café", false),
            ("É", "é", true),
            ("日本", "これは日本語", true),
            ("a.c", "abc", false),
            ("(x*", "f(X*2)", true),
            ("a  b", "a b", false),
            ("a\nb", "A\nB", true),
            ("🦀", "a 🦀 b", true),
            ("%", "100", false),
            ("_", "a_b", true),
            ("i\u{307}stanbul", "İSTANBUL", true),
            ("İstanbul", "i\u{307}stanbul", true),
            ("n", "İN", true),
            ("bi", "BİR", true),
            ("bir", "BİR", false),
            ("\\i", "\\I", true),
        ] {
            let finder = Finder::new(text).unwrap();
            assert_eq!(finder.is_in(content.as_bytes()), has, "{text} in {content}");
        }
    }

    #[test]
    fn every_letter_is_found_by_its_lower_case() {
        let mut missed = Vec::new();
        for letter in ('\0'..=char::MAX).filter(|it| it.to_lowercase().next() != Some(*it)) {
            let lower: String = letter.to_lowercase().collect();
            if !Finder::new(&lower)
                .unwrap()
                .is_in(format!("x{letter}y").as_bytes())
            {
                missed.push(letter);
            }
        }
        // Rust learns of a new Unicode before `regex` does. These are the few rare letters
        // that the last ones added, all behind the alphabets in use.
        assert!(missed.len() < 60, "{missed:?}");
        assert!(missed.iter().all(|it| *it > '\u{a7cb}'), "{missed:?}");
    }

    #[test]
    fn the_longest_text_is_accepted() {
        for text in ["ſ".repeat(2048), "🦀".repeat(1024), "k".repeat(4096)] {
            assert!(Finder::new(&text).unwrap().is_in(text.as_bytes()));
        }
    }
}
