//! How many connections are open, and when that is worth a warning or too many.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::FrameLimits;

pub(super) struct Room {
    open: AtomicUsize,
    many: usize,
    most: usize,
}

/// One connection. Its place is free when this is dropped.
pub(super) struct Inside(Arc<Room>);

impl Room {
    pub(super) fn new(limits: &FrameLimits) -> Arc<Self> {
        Arc::new(Self {
            open: AtomicUsize::new(0),
            many: limits.many_connections,
            most: limits.connections,
        })
    }

    /// None if it is full. Each entry has a count of its own, whoever leaves meanwhile, so
    /// the warning comes exactly once each time the number rises to `many`.
    pub(super) fn enter(self: &Arc<Self>) -> Option<Inside> {
        let free = |open| (open < self.most).then_some(open + 1);
        let before = self
            .open
            .try_update(Ordering::SeqCst, Ordering::SeqCst, free);
        let Ok(before) = before else {
            tracing::warn!(
                limit = self.most,
                "a caller was turned away: too many connections"
            );
            return None;
        };
        let open = before + 1;
        if open == self.many {
            tracing::warn!(open, limit = self.most, "many connections are open");
        }
        Some(Inside(self.clone()))
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}
