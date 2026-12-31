//! Bounded native catalog search with revision-bound cursors. Cursors retain no
//! server-side rows or leases: a changed store invalidates them.
//!
//! Cursors are not signed. Offset mode already lets any client read any page,
//! so a MAC protected nothing; the scope digest and instance id only catch a
//! cursor replayed against another query, owner or daemon process.
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use clip_api::{
    params::QueryParams,
    replies::{ErrorCode, History, Next},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, watch};
use uuid::Uuid;

use crate::{
    actions::{ApiError, Backend},
    model::{HistoryPage, HistoryQuery},
};

const CURSOR_SECONDS: u64 = 120;

pub(crate) struct HistorySearch {
    instance: String,
    started: Instant,
    admission: Arc<Semaphore>,
    /// The newest question of each caller that waits for a page.
    newest: Mutex<HashMap<String, watch::Sender<Newest>>>,
    /// Tells the questions apart without keeping their texts.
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
            instance: Uuid::new_v4().simple().to_string(),
            started: Instant::now(),
            admission: Arc::new(Semaphore::new(2)),
            newest: Mutex::default(),
            texts: RandomState::new(),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    token: u64,
    offset: usize,
    expires: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedCursor {
    #[serde(flatten)]
    cursor: Cursor,
    instance: String,
    scope: String,
}

#[derive(Clone, Copy, Serialize)]
struct CursorScope<'a> {
    query: &'a str,
    generation: u64,
    owner: Option<&'a str>,
    collapse: bool,
}

impl<'a> CursorScope<'a> {
    fn new(params: &'a QueryParams, owner: Option<&'a str>, collapse: bool) -> Self {
        Self {
            query: &params.query,
            generation: params.generation,
            owner,
            collapse,
        }
    }

    fn digest(&self) -> Result<String, ApiError> {
        let bytes = serde_json::to_vec(self).map_err(search_failed)?;
        Ok(hex::encode(&Sha256::digest(bytes)[..16]))
    }
}

impl Cursor {
    fn check(&self, token: u64) -> Result<(), ApiError> {
        (self.token == token).then_some(()).ok_or_else(stale)
    }
}

impl HistorySearch {
    fn decode(&self, value: &str, scope: CursorScope<'_>) -> Result<Cursor, ApiError> {
        if value.len() > 512 {
            return Err(stale());
        }
        let encoded: EncodedCursor = serde_json::from_str(value).map_err(|_| stale())?;
        if encoded.instance != self.instance
            || encoded.scope != scope.digest()?
            || encoded.cursor.expires <= self.started.elapsed().as_secs()
        {
            return Err(stale());
        }
        Ok(encoded.cursor)
    }
    fn encode(&self, cursor: Cursor, scope: CursorScope<'_>) -> Result<String, ApiError> {
        serde_json::to_string(&EncodedCursor {
            cursor,
            instance: self.instance.clone(),
            scope: scope.digest()?,
        })
        .map_err(search_failed)
    }
    /// The question that `query` asks. A look at the newest entries, without a text, is none.
    pub(crate) fn question(&self, query: &str, generation: u64) -> Question {
        let query = query.trim();
        Question((!query.is_empty()).then(|| self.texts.hash_one((query, generation))))
    }
    /// Run a query until the caller asks another question, which it does with every letter
    /// it types. A search through a large history takes a while, and only the last one is
    /// wanted: the ones before are given up, or the new one would have to wait for them.
    ///
    /// A `further` page is no new question. It may come late, when another text is wanted
    /// already, so it ends nothing; the next question ends it like any other.
    pub(crate) async fn newest<T>(
        &self,
        owner: Option<&str>,
        question: Question,
        further: bool,
        query: impl Future<Output = Result<T, ApiError>>,
    ) -> Result<T, ApiError> {
        let admitted = async {
            let _permit = self.admission.acquire().await.map_err(search_failed)?;
            query.await
        };
        let (Some(owner), Question(Some(_))) = (owner, question) else {
            return admitted.await;
        };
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
            Ok(_) = newest.wait_for(|it| it.turn != turn) => {
                Err(ApiError::new(ErrorCode::Superseded, "A newer clipboard search took the place of this one"))
            }
            answer = admitted => answer,
        }
    }

    /// One storage round trip per page: the page carries the catalog revision
    /// it was read at, so no separate before/after revision reads are needed.
    pub(crate) async fn query(
        &self,
        backend: &Backend,
        params: QueryParams,
        owner: Option<&str>,
        collapse: bool,
    ) -> Result<History, ApiError> {
        let cursor = params
            .cursor
            .as_deref()
            .map(|value| self.decode(value, CursorScope::new(&params, owner, collapse)))
            .transpose()?;
        let page = backend
            .query(HistoryQuery {
                query: params.query.clone(),
                generation: params.generation,
                offset: cursor.as_ref().map_or(0, |cursor| cursor.offset),
                limit: params.limit,
                collapse_self_echoes: collapse,
            })
            .await?;
        // The query engine selects only this page; no full-catalog reconstruction
        // or frontend-specific Rust ranking can bypass database search/limits.
        let cursor = match cursor {
            Some(cursor) => {
                cursor.check(page.revision)?;
                cursor
            }
            None => Cursor {
                token: page.revision,
                offset: 0,
                expires: self.started.elapsed().as_secs() + CURSOR_SECONDS,
            },
        };
        self.page(page, cursor, params, owner, collapse)
    }

    fn page(
        &self,
        page: HistoryPage,
        cursor: Cursor,
        params: QueryParams,
        owner: Option<&str>,
        collapse: bool,
    ) -> Result<History, ApiError> {
        let offset = cursor.offset;
        let token = cursor.token;
        let consumed = offset.saturating_add(page.entries.len());
        let has_more = page.has_more;
        let next = has_more
            .then(|| {
                self.encode(
                    Cursor {
                        token,
                        offset: consumed,
                        expires: cursor.expires,
                    },
                    CursorScope::new(&params, owner, collapse),
                )
            })
            .transpose()?;
        Ok(History {
            total: page.total,
            revision: token,
            snapshot_revision: token.to_string(),
            generation: params.generation,
            current: page.current,
            entries: page.entries,
            has_more,
            next: Next::Cursor {
                next_cursor: next,
                offset,
                search_limited: false,
            },
        })
    }
}
fn stale() -> ApiError {
    ApiError::new(
        ErrorCode::StaleCursor,
        "Clipboard history changed or the cursor expired; refresh the query",
    )
}

fn search_failed(_: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::SearchFailed, "Clipboard search failed")
}

#[cfg(test)]
mod tests {
    use super::{Cursor, CursorScope, HistorySearch};

    #[test]
    fn cursors_bind_owner_query_generation_policy_and_process_lifetime() {
        let search = HistorySearch::default();
        let scope = CursorScope {
            query: "cafe",
            generation: 7,
            owner: Some(":1.2"),
            collapse: true,
        };
        let encode = |expires| {
            search
                .encode(
                    Cursor {
                        token: 9,
                        offset: 200,
                        expires,
                    },
                    scope,
                )
                .unwrap()
        };
        let cursor = encode(120);
        assert_eq!(search.decode(&cursor, scope).unwrap().offset, 200);
        for changed in [
            CursorScope {
                query: "tea",
                ..scope
            },
            CursorScope {
                generation: 8,
                ..scope
            },
            CursorScope {
                owner: Some(":1.3"),
                ..scope
            },
            CursorScope {
                owner: None,
                ..scope
            },
            CursorScope {
                collapse: false,
                ..scope
            },
        ] {
            assert!(search.decode(&cursor, changed).is_err());
        }
        assert!(HistorySearch::default().decode(&cursor, scope).is_err());
        assert!(search.decode(&encode(0), scope).is_err());
        // Unsigned by design: an edited offset is just another offset query.
        let mut edited: serde_json::Value = serde_json::from_str(&cursor).unwrap();
        edited["offset"] = 201.into();
        assert_eq!(
            search.decode(&edited.to_string(), scope).unwrap().offset,
            201
        );
    }
}
