//! Pages of the history, one after the other, and of several questions only the newest.
//!
//! A cursor keeps no rows here: once the history has changed it is over. Nothing signs one,
//! because whoever can read a page can read all of them. It only must not be taken for the
//! cursor of another question, caller or daemon.
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use clip_api::{
    model::{History, Seal},
    params::{Cursor, Page, QueryParams},
    refusals::NoPage,
};
use shelllist_daemon_core::socket::{Answer, Refused};
use tokio::sync::{Semaphore, watch};

use crate::{
    actions::Backend,
    backend::operation_error,
    model::{HistoryPage, HistoryQuery},
};

const CURSOR_SECONDS: u64 = 120;

pub(crate) struct HistorySearch {
    started: Instant,
    admission: Arc<Semaphore>,
    /// The newest question of each caller that waits for a page.
    newest: Mutex<HashMap<String, watch::Sender<Newest>>>,
    /// Tells the questions apart without keeping their texts. Every daemon has another key.
    texts: RandomState,
}
#[derive(Default)]
struct Newest {
    /// How many there were. This is counted here: the generation is the caller's own number,
    /// and begins again when a view is opened again.
    turn: u64,
    question: Question,
}
/// A text to look for. Pages of the same are the same question.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Question(Option<u64>);
impl Default for HistorySearch {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            admission: Arc::new(Semaphore::new(2)),
            newest: Mutex::default(),
            texts: RandomState::new(),
        }
    }
}

/// A page of the history, until it gets its seal.
pub(crate) struct Found {
    page: HistoryPage,
    offset: usize,
    next: Option<Page>,
}

impl Found {
    pub fn revision(&self) -> u64 {
        self.page.revision
    }

    pub fn sealed(self, seal: Seal) -> History {
        let Self { page, offset, next } = self;
        History {
            total: page.total,
            revision: page.revision,
            generation: page.generation,
            offset,
            entries: page.entries,
            current: page.current,
            next,
            seal,
        }
    }
}

impl HistorySearch {
    /// The question that `query` asks. A look at the newest entries, without a text, is none.
    pub(crate) fn question(&self, query: &str, generation: u64) -> Question {
        let query = query.trim();
        Question((!query.is_empty()).then(|| self.texts.hash_one((query, generation))))
    }

    /// What a cursor is for: the text as it was sent, whoever asks, and how it is listed.
    fn scope(&self, params: &QueryParams, owner: &str, collapse: bool) -> u64 {
        let question = (&params.query, params.generation, owner, collapse);
        self.texts.hash_one(question)
    }

    /// Run a query until the caller asks another question, which it does with every letter
    /// it types. A search through a large history takes a while, and only the last one is
    /// wanted: the ones before are given up, or the new one would have to wait for them.
    ///
    /// A `further` page is no new question. It may come late, when another text is wanted
    /// already, so it ends nothing; the next question ends it like any other.
    pub(crate) async fn newest<T>(
        &self,
        owner: &str,
        question: Question,
        further: bool,
        query: impl Future<Output = Answer<T, NoPage>>,
    ) -> Answer<T, NoPage> {
        let admitted = async {
            let _permit = self.admission.acquire().await.map_err(operation_error)?;
            query.await
        };
        if question == Question::default() {
            return admitted.await;
        }
        let (mut newest, turn) = {
            let mut callers = self.newest.lock().unwrap_or_else(PoisonError::into_inner);
            callers.retain(|_, it| it.receiver_count() > 0);
            let caller = callers.entry(owner.to_owned()).or_default();
            caller.send_if_modified(|it| {
                let waits = it.question != Question::default();
                let another = it.question != question && !(further && waits);
                if another {
                    it.turn += 1;
                    it.question = question;
                }
                another
            });
            let turn = caller.borrow().turn;
            (caller.subscribe(), turn)
        };
        tokio::select! {
            biased;
            Ok(_) = newest.wait_for(|it| it.turn != turn) => Err(Refused::Said(NoPage::Superseded)),
            answer = admitted => answer,
        }
    }

    /// One storage round trip per page: the page carries the catalog revision
    /// it was read at, so no separate before/after revision reads are needed.
    pub(crate) async fn query(
        &self,
        backend: &Backend,
        params: QueryParams,
        owner: &str,
        collapse: bool,
    ) -> Answer<Found, NoPage> {
        let question = self.scope(&params, owner, collapse);
        let now = self.started.elapsed().as_secs();
        let (offset, known) = match params.page {
            Page::First => (0, None),
            Page::At(offset) => (offset, None),
            Page::After(cursor) if cursor.question != question || cursor.expires <= now => {
                return over();
            }
            Page::After(cursor) => (cursor.offset, Some(cursor)),
        };
        let page = backend
            .query(HistoryQuery {
                query: params.query,
                generation: params.generation,
                offset,
                limit: params.limit,
                collapse_self_echoes: collapse,
            })
            .await?;
        if known.is_some_and(|cursor| cursor.revision != page.revision) {
            return over();
        }
        let end = page.next_offset;
        let next = match params.page {
            Page::At(_) => end.map(Page::At),
            Page::First | Page::After(_) => end.map(|offset| {
                Page::After(Cursor {
                    revision: page.revision,
                    offset,
                    expires: known.map_or(now + CURSOR_SECONDS, |cursor| cursor.expires),
                    question,
                })
            }),
        };
        Ok(Found { page, offset, next })
    }
}

fn over<T>() -> Answer<T, NoPage> {
    Err(Refused::Said(NoPage::CursorOver))
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use clip_api::{
        params::{Cursor, Page, QueryParams},
        refusals::NoPage,
    };
    use shelllist_daemon_core::socket::Refused;

    use super::HistorySearch;
    use crate::{
        actions::Backend,
        fake::{FakeBackend, text_entry},
    };

    #[tokio::test]
    async fn cursors_bind_owner_query_generation_policy_and_process_lifetime() {
        let entries = ["cafe 1", "cafe 2", "cafe 3"].map(text_entry);
        let backend: Backend = Arc::new(FakeBackend::with_entries(entries.into()));
        let mut search = HistorySearch::default();
        let params = QueryParams {
            query: "cafe".into(),
            generation: 7,
            limit: 1,
            page: Page::First,
        };
        let first = search.query(&backend, params.clone(), ":1.2", true).await;
        let Some(Page::After(cursor)) = first.unwrap().next else {
            panic!("no cursor");
        };
        let after = |cursor| QueryParams {
            page: Page::After(cursor),
            ..params.clone()
        };
        let next = search.query(&backend, after(cursor), ":1.2", true).await;
        let next = next.unwrap();
        assert_eq!(next.offset, 1);
        // The end of a cursor does not move with its pages.
        let Some(Page::After(third)) = next.next else {
            panic!("no cursor");
        };
        assert_eq!((third.offset, third.expires), (2, cursor.expires));

        let over = Err(Refused::Said(NoPage::CursorOver));
        let other = HistorySearch::default();
        let tea = QueryParams {
            query: "tea".into(),
            ..after(cursor)
        };
        let later = QueryParams {
            generation: 8,
            ..after(cursor)
        };
        let old = Cursor {
            expires: 0,
            ..cursor
        };
        for (search, params, owner, collapse) in [
            (&search, tea, ":1.2", true),
            (&search, later, ":1.2", true),
            (&search, after(cursor), ":1.3", true),
            (&search, after(cursor), ":1.2", false),
            (&search, after(old), ":1.2", true),
            (&other, after(cursor), ":1.2", true),
        ] {
            let page = search.query(&backend, params, owner, collapse).await;
            assert_eq!(page.map(drop), over);
        }
        // Unsigned by design: an edited offset is just another offset query.
        let edited = Cursor {
            offset: 2,
            ..cursor
        };
        let page = search.query(&backend, after(edited), ":1.2", true).await;
        let page = page.unwrap();
        assert_eq!((page.offset, page.next), (2, None));
        // Two minutes later.
        search.started -= Duration::from_secs(121);
        let page = search.query(&backend, after(cursor), ":1.2", true).await;
        assert_eq!(page.map(drop), over);
    }
}
