//! The lists that callers gave to have them ranked. They are in memory only, each belongs to the
//! connection that it came over, and nobody else can ask for it.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use anyhow::{Context as _, Result};
use bar_api::status::search::{
    Catalog, Found, Item, MOST_BYTES, MOST_ITEMS, MOST_OWNER, MOST_QUERY, NotKept, NotRanked, Query,
};
use sha2::{Digest as _, Sha256};
use shelllist_daemon_core::{
    field_name,
    socket::{Body, Rule},
};
use shelllist_daemon_tokio::frames::{Caller, say};
use shelllist_search::{PreparedCatalog, SearchItem};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::activity::refusal::{Cause, check};

const MOST_CALLERS: usize = 64;
const MOST_CATALOGS: usize = 128;

struct Kept {
    revision: u64,
    bytes: usize,
    fingerprint: [u8; 32],
    prepared: Arc<PreparedCatalog>,
}

/// A caller, and the name that it gave to one of its lists.
type Key = (String, String);

#[derive(Default)]
struct Store {
    callers: HashMap<String, HashMap<String, Kept>>,
    /// The lists that are not ready yet, with a number of their own and their revision.
    coming: HashMap<Key, (u64, u64)>,
    next: u64,
}

/// A list that is not ready yet. Another one, a release and the end of the caller take its place
/// away, and then it is not kept.
struct Coming {
    store: Arc<Mutex<Store>>,
    key: Key,
    ticket: u64,
}

impl Drop for Coming {
    fn drop(&mut self) {
        let mut store = lock(&self.store);
        if store.is_coming(self) {
            store.coming.remove(&self.key);
        }
    }
}

#[derive(Clone)]
pub(super) struct Catalogs {
    store: Arc<Mutex<Store>>,
    workers: Arc<Semaphore>,
    /// A test stops the work on a list at this.
    #[cfg(test)]
    barrier: Arc<Mutex<Option<Arc<std::sync::Barrier>>>>,
}

impl Default for Catalogs {
    fn default() -> Self {
        Self {
            store: Arc::default(),
            workers: Arc::new(Semaphore::new(2)),
            #[cfg(test)]
            barrier: Arc::default(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn owner_is_right(owner: &str) -> Result<()> {
    let length = Rule::Length {
        least: 1,
        most: MOST_OWNER,
    };
    check(
        (1..=MOST_OWNER as usize).contains(&owner.len()),
        field_name!("owner"),
        length,
        "the name of a list has from 1 to 128 bytes",
    )
}

fn full() -> anyhow::Error {
    say(NotKept::Full, "there is no room for another list")
}

fn superseded() -> anyhow::Error {
    say(
        NotKept::Superseded,
        "the list was given up before it was ready",
    )
}

impl Store {
    fn is_coming(&self, coming: &Coming) -> bool {
        let ticket = self.coming.get(&coming.key).map(|(ticket, _)| *ticket);
        ticket == Some(coming.ticket)
    }
}

impl Catalogs {
    fn worker(&self) -> Result<OwnedSemaphorePermit> {
        let permit = Arc::clone(&self.workers).try_acquire_owned();
        permit.map_err(|error| Cause::Busy.after(error, "two lists are worked on already"))
    }

    pub(super) async fn keep(&self, caller: &Caller, catalog: Catalog) -> Result<()> {
        owner_is_right(&catalog.owner)?;
        let from_one = Rule::Range {
            least: 1,
            most: i64::MAX,
        };
        check(
            catalog.revision > 0,
            field_name!("revision"),
            from_one,
            "the number of a list is at least 1",
        )?;
        let length = Rule::Length {
            least: 0,
            most: MOST_ITEMS,
        };
        check(
            catalog.items.len() <= MOST_ITEMS as usize,
            field_name!("items"),
            length,
            "the list has more than 20000 entries",
        )?;
        let finite = |it: &Item| it.score.is_finite() && it.provider_priority.is_finite();
        check(
            catalog.items.iter().all(finite),
            field_name!("items"),
            Rule::Form,
            "a score is no number",
        )?;
        let permit = self.worker()?;
        let coming = self.reserve(caller, &catalog)?;
        let (owner, kept) = self.prepare(permit, catalog).await?;
        self.commit(&coming, owner, kept)
    }

    /// Lets the caller in, and no older list of the same name.
    fn reserve(&self, caller: &Caller, catalog: &Catalog) -> Result<Coming> {
        let key = (caller.id().to_owned(), catalog.owner.clone());
        let mut store = lock(&self.store);
        // What the end of the caller takes away must not come back after it.
        if caller.is_gone() {
            return Err(superseded());
        }
        let coming = store.coming.get(&key);
        if coming.is_some_and(|(_, revision)| *revision >= catalog.revision) {
            return Err(Cause::Busy.because("this list is worked on already"));
        }
        if !store.callers.contains_key(caller.id()) && store.callers.len() >= MOST_CALLERS {
            return Err(full());
        }
        store.callers.entry(caller.id().to_owned()).or_default();
        store.next = store.next.wrapping_add(1);
        let ticket = store.next;
        store.coming.insert(key.clone(), (ticket, catalog.revision));
        drop(store);
        Ok(Coming {
            store: Arc::clone(&self.store),
            key,
            ticket,
        })
    }

    async fn prepare(
        &self,
        permit: OwnedSemaphorePermit,
        catalog: Catalog,
    ) -> Result<(String, Kept)> {
        #[cfg(test)]
        let barrier = lock(&self.barrier).clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(test)]
            if let Some(barrier) = barrier {
                barrier.wait();
            }
            prepare(catalog)
        });
        prepared.await.context("the work on a list broke off")?
    }

    fn commit(&self, coming: &Coming, owner: String, kept: Kept) -> Result<()> {
        let mut store = lock(&self.store);
        if !store.is_coming(coming) {
            return Err(superseded());
        }
        store.coming.remove(&coming.key);
        // It is gone when the caller is.
        let lists = store.callers.get_mut(&coming.key.0);
        install(lists.ok_or_else(superseded)?, owner, kept)
    }

    pub(super) async fn rank(&self, caller: &str, query: Query) -> Result<Found> {
        owner_is_right(&query.owner)?;
        let length = Rule::Length {
            least: 0,
            most: MOST_QUERY,
        };
        check(
            query.text.len() <= MOST_QUERY as usize,
            field_name!("text"),
            length,
            "the text has more than 4096 bytes",
        )?;
        let prepared = {
            let store = lock(&self.store);
            let lists = store.callers.get(caller);
            let kept = lists.and_then(|lists| lists.get(&query.owner));
            let kept = kept
                .ok_or_else(|| say(NotRanked::NoCatalog, "the caller has no list of this name"))?;
            if kept.revision != query.revision {
                let sentence = "the list has another number";
                return Err(say(NotRanked::OtherRevision, sentence));
            }
            Arc::clone(&kept.prepared)
        };
        let permit = self.worker()?;
        let ranked = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            prepared.rank(query.owner, query.revision, &query.text).keys
        });
        let keys = ranked.await.context("the search broke off")?;
        Ok(Found { keys })
    }

    pub(super) fn release(&self, caller: &str, owner: String) {
        let mut store = lock(&self.store);
        if let Some(lists) = store.callers.get_mut(caller) {
            lists.remove(&owner);
        }
        store.coming.remove(&(caller.to_owned(), owner));
    }

    /// Everything of a caller that has gone.
    pub(super) fn forget(&self, caller: &str) {
        let mut store = lock(&self.store);
        store.callers.remove(caller);
        store.coming.retain(|(of, _), _| of != caller);
    }
}

/// Puts a list in the place of the one before it. The same one may come twice.
fn install(lists: &mut HashMap<String, Kept>, owner: String, kept: Kept) -> Result<()> {
    if let Some(before) = lists.get(&owner)
        && before.revision >= kept.revision
    {
        if before.revision == kept.revision && before.fingerprint == kept.fingerprint {
            return Ok(());
        }
        let sentence = "the number of a list must be higher than the one before";
        return Err(say(NotKept::NotNewer, sentence));
    }
    let others = lists.iter().filter(|(name, _)| **name != owner);
    let bytes: usize = others.map(|(_, kept)| kept.bytes).sum();
    let one_more = !lists.contains_key(&owner) && lists.len() >= MOST_CATALOGS;
    if one_more || bytes + kept.bytes > MOST_BYTES {
        return Err(full());
    }
    lists.insert(owner, kept);
    Ok(())
}

fn bytes(item: &Item) -> usize {
    let keywords = item.keywords.iter();
    let keywords: usize = keywords.map(|it| it.len() + size_of::<String>()).sum();
    size_of::<Item>() + item.key.len() + item.title.len() + item.subtitle.len() + keywords
}

fn prepare(catalog: Catalog) -> Result<(String, Kept)> {
    let bytes: usize = catalog.items.iter().map(bytes).sum();
    if bytes > MOST_BYTES {
        return Err(full());
    }
    // As they came: two lists are the same when their bytes are.
    let sent = Body::write(&catalog.items, u32::MAX).context("write a list once more")?;
    let fingerprint = Sha256::digest(sent.bytes()).into();
    drop(sent);
    let items = catalog.items.into_iter().map(|item| SearchItem {
        key: item.key,
        title: item.title,
        subtitle: item.subtitle,
        keywords: item.keywords,
        score: item.score,
        provider_priority: item.provider_priority,
    });
    let items: Vec<_> = items.collect();
    let kept = Kept {
        revision: catalog.revision,
        bytes,
        fingerprint,
        prepared: Arc::new(PreparedCatalog::new(&items)),
    };
    Ok((catalog.owner, kept))
}

#[cfg(test)]
mod tests;
