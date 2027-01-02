//! How much there may be of something that many have a part of.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use tokio::sync::Notify;

use super::FrameLimits;

/// What all connections of a daemon have together.
pub(super) struct Shares {
    pub(super) watches: Arc<Share>,
    /// Of states and events that are not written yet.
    pub(super) bytes: Arc<Share>,
}

impl Shares {
    pub(super) fn new(limits: &FrameLimits) -> Self {
        Self {
            watches: Share::new(limits.all_watches),
            bytes: Share::new(limits.all_unsent_bytes),
        }
    }
}

pub(super) struct Share {
    used: AtomicUsize,
    most: usize,
    freed: Notify,
}

/// A part of a share. It is free again when this is dropped.
pub(super) struct Part {
    of: Arc<Share>,
    size: usize,
}

impl Share {
    pub(super) fn new(most: usize) -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            most,
            freed: Notify::new(),
        })
    }

    /// `None` when there is not so much left. What is larger than all of it takes all of it.
    pub(super) fn take(self: &Arc<Self>, size: usize) -> Option<Part> {
        let size = size.min(self.most);
        let with = |used: usize| (used + size <= self.most).then_some(used + size);
        self.used
            .try_update(Ordering::SeqCst, Ordering::SeqCst, with)
            .ok()?;
        Some(Part {
            of: self.clone(),
            size,
        })
    }

    /// The same for what must come whatever else there is. The share may have less than nothing
    /// left then, and nobody else gets a part until it has.
    pub(super) fn take_anyway(self: &Arc<Self>, size: usize) -> Part {
        self.used.fetch_add(size, Ordering::SeqCst);
        Part {
            of: self.clone(),
            size,
        }
    }

    pub(super) fn is_used_up(&self) -> bool {
        self.used.load(Ordering::SeqCst) >= self.most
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
}

impl Drop for Part {
    fn drop(&mut self) {
        self.of.used.fetch_sub(self.size, Ordering::SeqCst);
        self.of.freed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::Share;
    use futures::{FutureExt as _, poll};
    use std::{pin::pin, sync::atomic::Ordering};

    #[tokio::test]
    async fn what_is_taken_is_missing_until_it_is_dropped() {
        let share = Share::new(10);
        let six = share.take(6).unwrap();
        assert!(share.take(5).is_none());
        let four = share.take(4).unwrap();
        assert!(share.take(1).is_none());
        let mut has = pin!(share.has(5));
        assert!(poll!(has.as_mut()).is_pending());
        drop(four);
        assert!(poll!(has.as_mut()).is_pending(), "only four are left");
        drop(six);
        assert!(poll!(has.as_mut()).is_ready());
        let all = share.take(11).unwrap();
        assert!(share.take(1).is_none(), "the large one has all of it");
        drop(all);
        let (six, seven) = (share.take(6).unwrap(), share.take_anyway(7));
        assert!(share.is_used_up() && share.take(1).is_none());
        drop(six);
        assert!(!share.is_used_up() && share.take(3).is_some());
        drop(seven);
        assert!(share.has(11).now_or_never().is_some());
        assert_eq!(share.used.load(Ordering::SeqCst), 0);
    }
}
