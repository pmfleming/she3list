//! How much there may be of something that many have a part of.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use tokio::sync::Notify;

use super::FrameLimits;

/// A body of so many bytes or fewer always has room as a request and as an answer, so that
/// nobody is kept from asking something small. How many of them there are has limits of its own.
pub(super) const SMALL: usize = 64 * 1024;

/// What a state or an event has beside its body while it waits: its place in the queue, and
/// what is around the body. Without this many that are small would count for nothing.
pub(super) const BESIDE: usize = 256;

/// What all connections of a daemon have together.
pub(super) struct Shares {
    pub(super) watches: Arc<Share>,
    /// Of states and events that are not written yet.
    pub(super) unsent: Arc<Share>,
    /// Of requests, from their header until their work has ended.
    pub(super) requests: Arc<Share>,
    /// Of answers that are not written yet.
    pub(super) answers: Arc<Share>,
}

impl Shares {
    pub(super) fn new(limits: &FrameLimits) -> Self {
        let bytes = |what, most| Share::new(Some(what), most);
        Self {
            watches: Share::new(Some("watches"), limits.all_watches),
            unsent: bytes("bytes of unsent states and events", limits.all_unsent_bytes),
            requests: bytes("bytes of requests", limits.all_request_bytes),
            answers: bytes("bytes of unsent answers", limits.all_answer_bytes),
        }
    }
}

pub(super) struct Share {
    /// For the journal. None for the share of one caller: that it is used up is no fault.
    name: Option<&'static str>,
    used: AtomicUsize,
    most: usize,
    freed: Notify,
    /// Somebody got nothing, and since then not half of it was free again.
    told: AtomicBool,
}

/// A part of a share. It is free again when this is dropped.
pub(super) struct Part {
    of: Arc<Share>,
    size: usize,
}

impl Share {
    pub(super) fn new(name: Option<&'static str>, most: usize) -> Arc<Self> {
        Arc::new(Self {
            name,
            used: AtomicUsize::new(0),
            most,
            freed: Notify::new(),
            told: AtomicBool::new(false),
        })
    }

    /// `None` when there is not so much left. What is larger than all of it takes all of it.
    pub(super) fn take(self: &Arc<Self>, size: usize) -> Option<Part> {
        let mut part = Part {
            of: self.clone(),
            size: 0,
        };
        part.resize(size).then_some(part)
    }

    pub(super) fn is_used_up(&self) -> bool {
        let is_used_up = self.used.load(Ordering::SeqCst) >= self.most;
        if is_used_up {
            self.tell();
        }
        is_used_up
    }

    /// The journal hears it once each time, and not again until half of it was free.
    fn tell(&self) {
        let Some(what) = self.name else { return };
        if !self.told.swap(true, Ordering::SeqCst) {
            let limit = self.most;
            tracing::warn!(
                what,
                limit,
                "all callers together have used up what there is"
            );
        }
    }

    /// Waits until there is so much left. Somebody else may be quicker to take it.
    pub(super) async fn has(&self, size: usize) {
        let size = size.min(self.most);
        loop {
            let freed = self.freed.notified();
            // From here on, what is given back is heard.
            if self.used.load(Ordering::SeqCst) + size <= self.most {
                return;
            }
            freed.await;
        }
    }

    fn give_back(&self, size: usize) {
        if size == 0 {
            return;
        }
        let used = self.used.fetch_sub(size, Ordering::SeqCst) - size;
        if used <= self.most / 2 {
            self.told.store(false, Ordering::SeqCst);
        }
        self.freed.notify_waiters();
    }
}

impl Part {
    /// Makes it larger or smaller. Whether there was so much left: if not, it is as before.
    pub(super) fn resize(&mut self, size: usize) -> bool {
        let of = &self.of;
        let size = size.min(of.most);
        if let Some(more) = size.checked_sub(self.size) {
            let with = |used: usize| (used + more <= of.most).then_some(used + more);
            let used = &of.used;
            if used
                .try_update(Ordering::SeqCst, Ordering::SeqCst, with)
                .is_err()
            {
                of.tell();
                return false;
            }
        } else {
            of.give_back(self.size - size);
        }
        self.size = size;
        true
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        self.of.give_back(self.size);
    }
}

/// Bytes that wait to be written, which count for their caller and for all together.
pub(super) struct Unsent([Part; 2]);

impl Unsent {
    /// `None` when there is not so much left, for this caller or in all.
    pub(super) fn take([own, all]: &[Arc<Share>; 2], size: usize) -> Option<Self> {
        Some(Self([own.take(size)?, all.take(size)?]))
    }

    /// Waits until there is so much left for both, and takes it.
    pub(super) async fn wait(shares: &[Arc<Share>; 2], size: usize) -> Self {
        loop {
            if let Some(unsent) = Self::take(shares, size) {
                return unsent;
            }
            for share in shares {
                share.has(size).await;
            }
        }
    }

    pub(super) fn resized(mut self, size: usize) -> Option<Self> {
        self.0.iter_mut().all(|it| it.resize(size)).then_some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{Share, Unsent};
    use futures::{FutureExt as _, poll};
    use std::{pin::pin, sync::atomic::Ordering};

    #[tokio::test]
    async fn what_is_taken_is_missing_until_it_is_dropped() {
        let share = Share::new(None, 10);
        let six = share.take(6).unwrap();
        assert!(share.take(5).is_none());
        let four = share.take(4).unwrap();
        assert!(share.is_used_up() && share.take(1).is_none());
        let mut has = pin!(share.has(5));
        assert!(poll!(has.as_mut()).is_pending());
        drop(four);
        assert!(poll!(has.as_mut()).is_pending(), "only four are left");
        drop(six);
        assert!(poll!(has.as_mut()).is_ready());
        let all = share.take(11).unwrap();
        assert!(share.take(1).is_none(), "the large one has all of it");
        drop(all);
        assert!(share.has(11).now_or_never().is_some());
        assert_eq!(share.used.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_part_grows_only_where_there_is_room() {
        let share = Share::new(None, 10);
        let (mut six, two) = (share.take(6).unwrap(), share.take(2).unwrap());
        assert!(!six.resize(9), "there are two more");
        assert!(share.take(2).is_some(), "it is as before");
        assert!(six.resize(8) && share.is_used_up());
        assert!(six.resize(1));
        assert_eq!(share.used.load(Ordering::SeqCst), 3);
        drop((six, two));
        assert_eq!(share.used.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn one_who_waits_has_nothing_of_the_one_share_while_the_other_is_used_up() {
        let shares = [Share::new(None, 10), Share::new(None, 10)];
        let others = shares[1].take(8).unwrap();
        assert!(Unsent::take(&shares, 3).is_none());
        let mut waiting = pin!(Unsent::wait(&shares, 3));
        assert!(poll!(waiting.as_mut()).is_pending());
        assert!(shares[0].take(10).is_some());
        drop(others);
        let unsent = waiting.await;
        assert!(shares.iter().all(|it| it.take(8).is_none()));
        assert!(unsent.resized(11).is_some_and(|_| shares[0].is_used_up()));
        assert!(shares.iter().all(|it| it.take(10).is_some()));
    }
}
