//! The search of the socket, over the history itself.
use clip_api::params::Page;
use tokio::task::JoinHandle;

use super::*;
use crate::{
    backend::ClipboardBackend,
    fake::{DetailsGate, FakeBackend},
    history::HistoryBackend,
    history_store::{HistoryStore, StorePolicy},
};

const MINE: &str = ":1.1";
const THEIRS: &str = ":1.2";

/// Every third of the entries has the word "orchard".
fn history(entries: usize) -> (tempfile::TempDir, HistoryStore, Arc<HistoryBackend>) {
    let directory = tempfile::tempdir().unwrap();
    let store = HistoryStore::open(&directory.path().join("history.db")).unwrap();
    store
        .apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
    for n in 0..entries {
        let word = if n % 3 == 0 { "Orchard" } else { "meadow" };
        let text = format!("made-up {word} {n}");
        store.insert("text/plain", text.as_bytes()).unwrap();
    }
    let backend = Arc::new(HistoryBackend::from_store(store.clone()));
    (directory, store, backend)
}
fn search(query: &str, generation: u64) -> SearchParams {
    SearchParams {
        query: query.into(),
        generation,
        ..SearchParams::default()
    }
}
fn query(text: &str, generation: u64, page: Page) -> QueryParams {
    QueryParams {
        query: text.into(),
        generation,
        page,
        ..QueryParams::default()
    }
}
/// Ask until the page is full or the search is at its end, as a caller does.
async fn filled(api: &ApiService, params: &SearchParams, owner: &str) -> Answer<Search, NoPage> {
    loop {
        let found = api.history_search(params.clone(), owner).await?;
        if found.complete || found.entries.len() == params.limit {
            return Ok(found);
        }
    }
}
fn previews(entries: &[clip_api::model::EntrySummary]) -> Vec<&str> {
    entries.iter().map(|it| it.preview.as_str()).collect()
}
/// An api whose queries wait, and what starts one of them.
struct Waiting {
    api: Arc<ApiService>,
    gate: Arc<DetailsGate>,
}
impl Waiting {
    fn new() -> Self {
        let gate = DetailsGate::new(0);
        let mut backend = FakeBackend::default();
        backend.hooks.query_gate = Some(gate.clone());
        let api = Arc::new(ApiService::new(Arc::new(backend)));
        Self { api, gate }
    }
    fn start(
        &self,
        owner: &'static str,
        params: QueryParams,
    ) -> JoinHandle<Answer<History, NoPage>> {
        let api = self.api.clone();
        tokio::spawn(async move { api.history_query(params, owner).await })
    }
}
/// It ends because another question was asked, and not because the gate has opened.
async fn superseded(question: JoinHandle<Answer<History, NoPage>>) {
    let ended = tokio::time::timeout(Duration::from_secs(30), question).await;
    let ended = ended.expect("the older question goes on").unwrap();
    assert_eq!(ended, Err(Refused::Said(NoPage::Superseded)));
}

#[tokio::test]
async fn a_search_is_read_page_by_page_until_the_history_changes() {
    let (_directory, store, backend) = history(90);
    let api = ApiService::new(backend);
    let ask = async |params| filled(&api, &params, MINE).await;
    let page = |offset, revision| SearchParams {
        offset,
        revision,
        limit: 20,
        ..search("ORCHARD", 3)
    };
    let first = ask(page(0, None)).await.unwrap();
    assert!(first.seal.revision > 0);
    assert_eq!((first.generation, first.entries_total), (3, 90));
    let rest = ask(page(20, Some(first.revision))).await.unwrap();
    assert_eq!(rest.offset, 20);
    // The last page is only filled at the end, so this one tells the whole result.
    assert_eq!((rest.complete, rest.found, rest.searched), (true, 30, 90));
    let found = [previews(&first.entries), previews(&rest.entries)].concat();
    let expected: Vec<_> = (0..30)
        .map(|n| format!("made-up Orchard {}", 87 - n * 3))
        .collect();
    assert_eq!(found, expected);
    // The other method gives the same answer, whole.
    let whole = QueryParams {
        limit: 200,
        ..query("orchard", 0, Page::First)
    };
    let whole = api.history_query(whole, MINE).await.unwrap();
    assert_eq!(whole.total, 30);
    assert_eq!(previews(&whole.entries), expected);

    let all = ask(SearchParams {
        limit: 5,
        ..search("", 4)
    })
    .await
    .unwrap();
    assert_eq!((all.complete, all.found), (true, 90));
    assert!(all.current.is_some());
    assert_eq!(all.entries.len(), 5);

    store.insert("text/plain", b"a new orchard").unwrap();
    let stale = ask(page(20, Some(first.revision))).await;
    assert_eq!(stale, Err(Refused::Said(NoPage::CursorOver)));
    let again = ask(search("orchard", 5)).await.unwrap();
    assert_eq!(previews(&again.entries)[0], "a new orchard");

    let long = search(&"x".repeat(5000), 0);
    let many = SearchParams {
        limit: 201,
        ..search("x", 0)
    };
    let (least, most) = (0, clip_api::MAX_QUERY_BYTES as u32);
    let length = Rule::Length { least, most };
    let range = Rule::Range {
        least: 1,
        most: 200,
    };
    for (params, field, rule) in [
        (long, field_name!("query"), length),
        (many, field_name!("limit"), range),
    ] {
        assert_eq!(ask(params).await, Err(Refused::Invalid { field, rule }));
    }
}

/// A search ends with the connection of the one who asked, and nobody else's does.
#[tokio::test]
async fn a_search_belongs_to_its_caller() {
    let (_directory, _store, backend) = history(9);
    let api = ApiService::new(backend.clone());
    let owners = || {
        let mut owners = backend.search_owners();
        owners.sort();
        owners
    };
    for owner in [MINE, THEIRS] {
        let answer = filled(&api, &search("orchard", 2), owner).await;
        assert_eq!(answer.unwrap().found, 3);
    }
    assert_eq!(owners(), [MINE, THEIRS]);
    api.release_owner(MINE).await;
    assert_eq!(owners(), [THEIRS]);
    // An empty text is no search.
    api.history_search(search("", 3), THEIRS).await.unwrap();
    assert!(owners().is_empty());
}

/// Whoever types asks again with every letter. Only the last question is worth an answer.
#[tokio::test]
async fn a_newer_question_ends_the_one_that_waits_and_no_other() {
    let waiting = Waiting::new();
    let start = |owner, generation| waiting.start(owner, query("a", generation, Page::First));
    let first = start(MINE, 1);
    waiting.gate.entered.notified().await;
    let other = start(THEIRS, 1);
    waiting.gate.entered.notified().await;
    // Both places are taken. These wait for one and are not refused.
    let third = start(":1.3", 1);
    let second = start(MINE, 2);
    superseded(first).await;
    waiting.gate.release.add_permits(3);
    for answer in [other, third, second] {
        answer.await.unwrap().unwrap();
    }
}

/// A view that is opened again on the same connection counts from the beginning again.
#[tokio::test]
async fn the_question_asked_last_wins_whatever_its_number_is() {
    let waiting = Waiting::new();
    let start = |text, generation| waiting.start(MINE, query(text, generation, Page::First));
    let first = start("orchard", 5);
    waiting.gate.entered.notified().await;
    // Another page of the same, and a look at the newest entries, are no other question.
    let same = start("orchard", 5);
    waiting.gate.entered.notified().await;
    let newest = start("", 0);
    let second = start("meadow", 0);
    superseded(first).await;
    superseded(same).await;
    waiting.gate.release.add_permits(2);
    for answer in [newest, second] {
        answer.await.unwrap().unwrap();
    }
}

/// A page that comes late, or for another view on the same connection, is no new question.
#[tokio::test]
async fn a_further_page_ends_no_other_question() {
    let waiting = Waiting::new();
    let asked = waiting.start(MINE, query("meadow", 0, Page::First));
    waiting.gate.entered.notified().await;
    let page = waiting.start(MINE, query("orchard", 0, Page::At(10)));
    waiting.gate.entered.notified().await;
    let of_an_earlier_daemon = Page::After(clip_api::examples::cursor());
    let cursor = waiting.start(MINE, query("orchard", 0, of_an_earlier_daemon));
    waiting.gate.release.add_permits(2);
    for answer in [asked, page] {
        answer.await.unwrap().unwrap();
    }
    let over = Err(Refused::Said(NoPage::CursorOver));
    assert_eq!(cursor.await.unwrap(), over);
}

/// The same for the search in the background: the one that runs goes on.
#[tokio::test]
async fn a_further_page_of_another_text_does_not_take_the_place_of_a_search() {
    let (_directory, store, backend) = history(9);
    let api = ApiService::new(backend.clone());
    let kept = |text: &str| {
        let kept = backend.kept_search(MINE);
        kept.is_some_and(|it| it.is(&store.search(text, true).unwrap()))
    };
    let second = |text| SearchParams {
        offset: 1,
        ..search(text, 0)
    };
    api.history_search(search("meadow", 0), MINE).await.unwrap();
    assert!(kept("meadow"));
    let page = api.history_search(second("orchard"), MINE).await.unwrap();
    assert_eq!(page.found, 3);
    assert!(kept("meadow"));
    // Of the same text it is the same search, also in a history that has changed.
    store.insert("text/plain", b"made-up meadow 9").unwrap();
    api.history_search(second("meadow"), MINE).await.unwrap();
    assert!(kept("meadow"));
    store.shutdown().unwrap();
}

/// Whoever copies all the time does not keep the others from an answer.
#[tokio::test]
async fn a_search_is_answered_although_the_history_never_rests() {
    let mut backend = FakeBackend::default();
    backend.hooks.restless = Some(Arc::default());
    let api = ApiService::new(Arc::new(backend));
    let page = api.history_query(query("a", 0, Page::First), MINE).await;
    page.unwrap();
    api.history_search(search("a", 0), MINE).await.unwrap();
}
