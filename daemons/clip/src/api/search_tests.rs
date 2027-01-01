//! The search of the socket, over the history itself.
use super::*;
use crate::{
    backend::ClipboardBackend,
    fake::{DetailsGate, FakeBackend},
    history::HistoryBackend,
    history_store::{HistoryStore, StorePolicy},
};
use serde_json::json;

const SEARCH: &str = "clipboard.history.search";
const QUERY: &str = "clipboard.history.query";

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
async fn ask(api: &ApiService, method: &str, params: Value, owner: &str) -> Value {
    api.dispatch_owned(method, params, Some(owner.into())).await
}
/// Ask until the page is full or the search is at its end, as a caller does.
async fn filled(api: &ApiService, params: Value, owner: &str) -> Value {
    loop {
        let answer = ask(api, SEARCH, params.clone(), owner).await;
        let search = &answer["data"]["search"];
        let limit = params["limit"].as_u64().unwrap_or(200) as usize;
        if answer["ok"] != true
            || search["complete"] == true
            || search["entries"].as_array().unwrap().len() == limit
        {
            return answer;
        }
    }
}
fn previews(search: &Value) -> Vec<String> {
    let entries = search["entries"].as_array().unwrap().iter();
    entries
        .map(|it| it["preview"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_search_is_read_page_by_page_until_the_history_changes() {
    let (_directory, store, backend) = history(90);
    let api = ApiService::new(backend);
    let ask = async |params| filled(&api, params, ":1.1").await;
    let page = |offset, revision: &Value| {
        json!({"query":"ORCHARD", "generation":3, "offset":offset, "limit":20,
            "snapshot_revision":revision})
    };
    let first = ask(json!({"query":"ORCHARD", "generation":3, "limit":20})).await;
    assert_eq!(first["ok"], true, "{first}");
    assert!(first["data"]["_history"]["revision"].is_u64());
    let first = &first["data"]["search"];
    assert_eq!(first["generation"], 3);
    assert_eq!(first["entries_total"], 90);
    let revision = &first["snapshot_revision"];
    let rest = ask(page(20, revision)).await;
    let rest = &rest["data"]["search"];
    assert_eq!(rest["offset"], 20);
    // The last page is only filled at the end, so this one tells the whole result.
    assert_eq!(
        (&rest["complete"], &rest["found"], &rest["searched"]),
        (&json!(true), &json!(30), &json!(90))
    );
    let found: Vec<_> = [previews(first), previews(rest)].concat();
    let expected: Vec<_> = (0..30)
        .map(|n| format!("made-up Orchard {}", 87 - n * 3))
        .collect();
    assert_eq!(found, expected);
    // The old method gives the same answer, whole.
    let whole = api
        .dispatch(QUERY, json!({"query":"orchard", "limit":200}))
        .await;
    assert_eq!(whole["data"]["history"]["total"], 30);
    assert_eq!(previews(&whole["data"]["history"]), expected);

    let all = ask(json!({"generation":4, "limit":5})).await;
    let all = &all["data"]["search"];
    assert_eq!(
        (&all["complete"], &all["found"], all["current"].is_object()),
        (&json!(true), &json!(90), true)
    );
    assert_eq!(previews(all).len(), 5);

    store.insert("text/plain", b"a new orchard").unwrap();
    let stale = ask(page(20, revision)).await;
    assert_eq!(stale["error"]["code"], "stale-cursor", "{stale}");
    let again = ask(json!({"query":"orchard", "generation":5})).await;
    assert_eq!(previews(&again["data"]["search"])[0], "a new orchard");
    for refused in [
        json!({"query":"x".repeat(5000)}),
        json!({"query":"x", "limit":201}),
        json!({"query":"x", "cursor":"y"}),
    ] {
        assert_eq!(ask(refused).await["error"]["code"], "validation-error");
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
    for owner in [":1.1", ":1.2"] {
        let params = json!({"query":"orchard", "generation":2});
        let answer = filled(&api, params, owner);
        assert_eq!(answer.await["data"]["search"]["found"], 3);
    }
    assert_eq!(owners(), [":1.1", ":1.2"]);
    assert!(api.resource_owners().await.contains(":1.1"));
    api.release_owner(":1.1").await;
    assert_eq!(owners(), [":1.2"]);
    // An empty text is no search.
    ask(&api, SEARCH, json!({"generation":3}), ":1.2").await;
    assert!(owners().is_empty());
}

/// Whoever types asks again with every letter. Only the last question is worth an answer.
#[tokio::test]
async fn a_newer_question_ends_the_one_that_waits_and_no_other() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::default();
    backend.hooks.query_gate = Some(gate.clone());
    let api = Arc::new(ApiService::new(Arc::new(backend)));
    let start = |owner: Option<&str>, generation: u64| {
        let (api, owner) = (api.clone(), owner.map(str::to_owned));
        let params = json!({"query":"a", "generation":generation, "cursor_mode":true});
        tokio::spawn(async move { api.dispatch_owned(QUERY, params, owner).await })
    };
    let first = start(Some(":1.1"), 1);
    gate.entered.notified().await;
    let other = start(Some(":1.2"), 1);
    gate.entered.notified().await;
    // Both places are taken. These wait for one and are not refused.
    let third = start(None, 1);
    let second = start(Some(":1.1"), 2);
    let ended = tokio::time::timeout(Duration::from_secs(30), first).await;
    let ended = ended.expect("the older question goes on").unwrap();
    assert_eq!(ended["error"]["code"], "superseded", "{ended}");
    gate.release.add_permits(3);
    for answer in [other, third, second] {
        let answer = answer.await.unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
    }
}

/// A view that is opened again on the same connection counts from the beginning again.
#[tokio::test]
async fn the_question_asked_last_wins_whatever_its_number_is() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::default();
    backend.hooks.query_gate = Some(gate.clone());
    let api = Arc::new(ApiService::new(Arc::new(backend)));
    let start = |query: &str, generation: u64| {
        let api = api.clone();
        let params = json!({"query":query, "generation":generation});
        tokio::spawn(async move { ask(&api, QUERY, params, ":1.1").await })
    };
    let first = start("orchard", 5);
    gate.entered.notified().await;
    // Another page of the same, and a look at the newest entries, are no other question.
    let same = start("orchard", 5);
    gate.entered.notified().await;
    let newest = start("", 0);
    let second = start("meadow", 0);
    for ended in [first, same] {
        let ended = tokio::time::timeout(Duration::from_secs(30), ended).await;
        let ended = ended.expect("the older question goes on").unwrap();
        assert_eq!(ended["error"]["code"], "superseded", "{ended}");
    }
    gate.release.add_permits(2);
    for answer in [newest, second] {
        let answer = answer.await.unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
    }
}

/// A page that comes late, or for another view on the same connection, is no new question.
#[tokio::test]
async fn a_further_page_ends_no_other_question() {
    let gate = DetailsGate::new(0);
    let mut backend = FakeBackend::default();
    backend.hooks.query_gate = Some(gate.clone());
    let api = Arc::new(ApiService::new(Arc::new(backend)));
    let start = |params: Value| {
        let api = api.clone();
        tokio::spawn(async move { ask(&api, QUERY, params, ":1.1").await })
    };
    let asked = start(json!({"query":"meadow"}));
    gate.entered.notified().await;
    let page = start(json!({"query":"orchard", "offset":10}));
    gate.entered.notified().await;
    let cursor = json!({"query":"orchard", "cursor_mode":true, "cursor":"of an earlier daemon"});
    let cursor = start(cursor);
    gate.release.add_permits(2);
    for answer in [asked, page] {
        let answer = answer.await.unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
    }
    assert_eq!(cursor.await.unwrap()["error"]["code"], "stale-cursor");
}

/// The same for the search in the background: the one that runs goes on.
#[tokio::test]
async fn a_further_page_of_another_text_does_not_take_the_place_of_a_search() {
    let (_directory, store, backend) = history(9);
    let api = ApiService::new(backend.clone());
    let kept = |text: &str| {
        let kept = backend.kept_search(":1.1");
        kept.is_some_and(|it| it.is(&store.search(text, true).unwrap()))
    };
    ask(&api, SEARCH, json!({"query":"meadow"}), ":1.1").await;
    assert!(kept("meadow"));
    let page = json!({"query":"orchard", "offset":1});
    let page = ask(&api, SEARCH, page, ":1.1").await;
    assert_eq!(page["data"]["search"]["found"], 3, "{page}");
    assert!(kept("meadow"));
    // Of the same text it is the same search, also in a history that has changed.
    store.insert("text/plain", b"made-up meadow 9").unwrap();
    ask(&api, SEARCH, json!({"query":"meadow", "offset":1}), ":1.1").await;
    assert!(kept("meadow"));
    store.shutdown().unwrap();
}

/// Whoever copies all the time does not keep the others from an answer.
#[tokio::test]
async fn a_search_is_answered_although_the_history_never_rests() {
    let mut backend = FakeBackend::default();
    backend.hooks.restless = Some(Arc::default());
    let api = ApiService::new(Arc::new(backend));
    for method in [QUERY, SEARCH] {
        let answer = ask(&api, method, json!({"query":"a"}), ":1.1").await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
}
