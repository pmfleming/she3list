//! Ephemeral, transport-owned result catalogs. No persistence or domain effects.
use super::owner::Owner;
use crate::api::{error, success};
use crate::protocol::decode_request_text;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use shelllist_search::{PreparedCatalog, SearchItem};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_CLIENTS: usize = 64;
const MAX_CATALOGS: usize = 128;
const MAX_ITEMS: usize = 20_000;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogRequest {
    owner: String,
    revision: u64,
    items: Vec<SearchItem>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryRequest {
    owner: String,
    revision: u64,
    generation: u64,
    query: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseRequest {
    owner: String,
}

struct Catalog {
    revision: u64,
    bytes: usize,
    fingerprint: [u8; 32],
    prepared: Arc<PreparedCatalog>,
}
type Catalogs = HashMap<String, HashMap<String, Catalog>>;
#[derive(Default)]
struct Store {
    clients: Catalogs,
    pending: HashMap<(String, String), (u64, u64)>,
    next: u64,
}
struct Preparation {
    store: Arc<Mutex<Store>>,
    key: (String, String),
    ticket: u64,
}
impl Drop for Preparation {
    fn drop(&mut self) {
        let mut store = lock(&self.store);
        if store
            .pending
            .get(&self.key)
            .is_some_and(|(ticket, _)| *ticket == self.ticket)
        {
            store.pending.remove(&self.key);
        }
    }
}

#[derive(Clone)]
pub(super) struct Search {
    catalogs: Arc<Mutex<Store>>,
    workers: Arc<Semaphore>,
    #[cfg(test)]
    preparation_barrier: Arc<Mutex<Option<Arc<std::sync::Barrier>>>>,
}
impl Default for Search {
    fn default() -> Self {
        Self {
            catalogs: Arc::default(),
            workers: Arc::new(Semaphore::new(2)),
            #[cfg(test)]
            preparation_barrier: Arc::default(),
        }
    }
}
/// A response either way: errors are protocol error responses, not failures.
type Reply = Result<Value, Value>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn busy(message: &str) -> Value {
    error("busy", message)
}

impl Search {
    /// Requests decode from their text; a catalog never becomes a value tree.
    pub(super) async fn call(&self, method: &str, params_json: &str, owner: &Owner) -> Value {
        if !owner.exists().await {
            return error("owner-lost", "search caller disconnected");
        }
        self.dispatch(method, params_json, owner)
            .await
            .unwrap_or_else(|response| response)
    }

    async fn dispatch(&self, method: &str, params_json: &str, owner: &Owner) -> Reply {
        match method {
            "search.catalog" => {
                self.catalog(decode_request_text(params_json, method)?, owner)
                    .await
            }
            "search.query" => {
                self.query(decode_request_text(params_json, method)?, owner)
                    .await
            }
            "search.release" => Ok(self.release(decode_request_text(params_json, method)?, owner)),
            _ => Ok(crate::api::unsupported_method(method)),
        }
    }

    fn worker(&self) -> Result<OwnedSemaphorePermit, Value> {
        self.workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy("search workers are busy"))
    }

    async fn catalog(&self, request: CatalogRequest, owner: &Owner) -> Reply {
        if !valid_owner(&request.owner) || request.revision == 0 || request.items.len() > MAX_ITEMS
        {
            return Err(error(
                "validation-error",
                "invalid search owner, revision or catalog size",
            ));
        }
        let permit = self.worker()?;
        let preparation = self.reserve(owner, &request)?;
        let (logical_owner, catalog) = self.prepare(permit, request).await?;
        if !owner.exists().await {
            return Err(error(
                "owner-lost",
                "search caller disconnected during preparation",
            ));
        }
        // The store guard is released before `preparation` drops and relocks.
        self.commit(owner, &preparation, logical_owner, catalog)
    }

    /// Admits the client and fences this preparation against older or
    /// concurrent revisions of the same logical owner.
    fn reserve(&self, owner: &Owner, request: &CatalogRequest) -> Result<Preparation, Value> {
        let key = (owner.name().to_owned(), request.owner.clone());
        let mut store = lock(&self.catalogs);
        if store
            .pending
            .get(&key)
            .is_some_and(|(_, revision)| *revision >= request.revision)
        {
            return Err(busy("catalog revision is already preparing"));
        }
        let fresh = !store.clients.contains_key(owner.name());
        if fresh && store.clients.len() >= MAX_CLIENTS {
            return Err(busy("search client capacity reached"));
        }
        store.clients.entry(owner.name().into()).or_default();
        store.next = store.next.wrapping_add(1);
        let ticket = store.next;
        store
            .pending
            .insert(key.clone(), (ticket, request.revision));
        drop(store);
        if fresh {
            self.reclaim_on_close(owner.clone());
        }
        Ok(Preparation {
            store: self.catalogs.clone(),
            key,
            ticket,
        })
    }

    fn reclaim_on_close(&self, owner: Owner) {
        let catalogs = self.catalogs.clone();
        tokio::spawn(async move {
            owner.closed().await;
            let mut store = lock(&catalogs);
            store.clients.remove(owner.name());
            store
                .pending
                .retain(|(transport, _), _| transport != owner.name());
        });
    }

    async fn prepare(
        &self,
        permit: OwnedSemaphorePermit,
        request: CatalogRequest,
    ) -> Result<(String, Catalog), Value> {
        #[cfg(test)]
        let barrier = lock(&self.preparation_barrier).clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(test)]
            if let Some(barrier) = barrier {
                barrier.wait();
            }
            prepare_catalog(request)
        })
        .await
        .unwrap_or_else(|_| Err(error("internal-error", "search preparation worker failed")))
    }

    fn commit(
        &self,
        owner: &Owner,
        preparation: &Preparation,
        logical_owner: String,
        catalog: Catalog,
    ) -> Reply {
        let mut store = lock(&self.catalogs);
        if store
            .pending
            .get(&preparation.key)
            .map(|(ticket, _)| *ticket)
            != Some(preparation.ticket)
        {
            return Err(error(
                "catalog-released",
                "catalog was released or superseded during preparation",
            ));
        }
        store.pending.remove(&preparation.key);
        let catalogs = &mut store.clients;
        if !catalogs.contains_key(owner.name()) && catalogs.len() >= MAX_CLIENTS {
            return Err(busy("search client capacity reached"));
        }
        install(
            catalogs.entry(owner.name().into()).or_default(),
            logical_owner,
            catalog,
        )
    }

    async fn query(&self, request: QueryRequest, owner: &Owner) -> Reply {
        if !valid_owner(&request.owner) || request.query.len() > 4096 {
            return Err(error(
                "validation-error",
                "invalid search owner or query size",
            ));
        }
        let prepared = {
            let store = lock(&self.catalogs);
            let catalog = store
                .clients
                .get(owner.name())
                .and_then(|client| client.get(&request.owner))
                .ok_or_else(|| {
                    error(
                        "catalog-not-found",
                        "search catalog was released or caller changed",
                    )
                })?;
            if catalog.revision != request.revision {
                return Err(error(
                    "stale-catalog",
                    "query does not target the current catalog",
                ));
            }
            catalog.prepared.clone()
        };
        let permit = self.worker()?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let response = prepared.rank(request.owner, request.generation, &request.query);
            success(
                json!({"owner":response.owner, "generation":response.generation,
                "revision":request.revision, "keys":response.keys}),
            )
        })
        .await
        .map_err(|_| error("internal-error", "search worker failed"))
    }

    fn release(&self, request: ReleaseRequest, owner: &Owner) -> Value {
        let mut store = lock(&self.catalogs);
        store
            .pending
            .remove(&(owner.name().into(), request.owner.clone()));
        if let Some(client) = store.clients.get_mut(owner.name()) {
            client.remove(&request.owner);
        }
        success(json!({"owner":request.owner}))
    }
}

/// Replaces a logical owner's catalog within the client's bounds; an equal
/// replay of the current revision is idempotent.
fn install(
    client: &mut HashMap<String, Catalog>,
    logical_owner: String,
    catalog: Catalog,
) -> Reply {
    if let Some(previous) = client.get(&logical_owner)
        && previous.revision >= catalog.revision
    {
        if previous.revision == catalog.revision && previous.fingerprint == catalog.fingerprint {
            return Ok(success(
                json!({"owner":logical_owner, "revision":catalog.revision}),
            ));
        }
        return Err(error(
            "stale-catalog",
            "search catalog revision must increase",
        ));
    }
    let other_bytes: usize = client
        .iter()
        .filter(|(key, _)| *key != &logical_owner)
        .map(|(_, catalog)| catalog.bytes)
        .sum();
    if (!client.contains_key(&logical_owner) && client.len() >= MAX_CATALOGS)
        || other_bytes + catalog.bytes > MAX_BYTES
    {
        return Err(busy("search catalog capacity reached"));
    }
    let revision = catalog.revision;
    client.insert(logical_owner.clone(), catalog);
    Ok(success(json!({"owner":logical_owner, "revision":revision})))
}

fn prepare_catalog(request: CatalogRequest) -> Result<(String, Catalog), Value> {
    let bytes = request
        .items
        .iter()
        .map(|item| {
            std::mem::size_of::<SearchItem>()
                + item.key.len()
                + item.title.len()
                + item.subtitle.len()
                + item
                    .keywords
                    .iter()
                    .map(|keyword| keyword.len() + std::mem::size_of::<String>())
                    .sum::<usize>()
        })
        .sum::<usize>();
    if bytes > MAX_BYTES
        || request
            .items
            .iter()
            .any(|item| !item.score.is_finite() || !item.provider_priority.is_finite())
    {
        return Err(error(
            "validation-error",
            "search catalog exceeds its bounds",
        ));
    }
    // The canonical encoding of the typed items, streamed into the digest
    // rather than collected into a buffer. Raw request text would not do: it
    // differs between equal catalogs (key order, spacing, escapes, number
    // spelling), so an idempotent replay could be refused as stale.
    let mut digest = DigestWriter(Sha256::new());
    serde_json::to_writer(&mut digest, &request.items)
        .map_err(|_| error("validation-error", "search catalog is not serializable"))?;
    let fingerprint = digest.0.finalize().into();
    let prepared = Arc::new(PreparedCatalog::new(&request.items));
    Ok((
        request.owner,
        Catalog {
            revision: request.revision,
            bytes,
            fingerprint,
            prepared,
        },
    ))
}

struct DigestWriter(Sha256);
impl std::io::Write for DigestWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn valid_owner(owner: &str) -> bool {
    !owner.is_empty() && owner.len() <= 128
}

#[cfg(test)]
mod tests;
