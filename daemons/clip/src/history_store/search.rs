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
/// How many searches leave something behind for the next one.
const REMEMBERED: usize = 3;
const CHUNK_BYTES: usize = 1024 * 1024;

/// A running or finished search. Clones are the same search.
#[derive(Clone)]
pub struct Search(Arc<Shared>);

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
            .map(Search)
    }

    /// What is known for `text` before it begins. An entry without a part of the text does
    /// not have the whole text either, so every further letter has less to look through.
    fn known(&self, text: &str) -> HashMap<i64, (u64, bool)> {
        let of = |it: &Remembered| it.verdicts.entries().clone();
        if let Some(same) = self.0.iter().rev().find(|it| it.verdicts.text == text) {
            return of(same);
        }
        let parts = self.0.iter().filter(|it| text.contains(&it.verdicts.text));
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
        let mut recent = self.recent();
        if let Some(search) = recent.alive(text, collapse_self_echoes, revision) {
            return Ok(search);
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
        };
        recent.0.retain(|it| it.verdicts.text != text);
        while recent.0.len() >= REMEMBERED {
            recent.0.pop_front();
        }
        recent.0.push_back(Remembered {
            verdicts,
            search: Arc::downgrade(&shared),
            finished: None,
        });
        drop(recent);
        thread::Builder::new()
            .name("clipboard-search".into())
            .spawn(move || run.to_the_end())
            .map_err(operation_error)?;
        Ok(Search(shared))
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
        let collapse = search.0.collapse;
        let (mut page, numbers) = {
            let progress = search.0.progress.borrow();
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
    /// Wait until the search is over or has found `count` entries.
    pub async fn found(&self, count: usize) {
        let mut progress = self.0.progress.subscribe();
        // The sender cannot go away while `self` is here.
        let _ = progress
            .wait_for(|it| it.complete || it.failed.is_some() || it.found.len() >= count)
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
    fn to_the_end(self) {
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
