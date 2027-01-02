//! What a daemon has begun and waits for when it goes away.
use std::time::Duration;

use shelllist_daemon_core::socket::{Answer, NotDone, Refused};
use tokio::sync::watch;

use crate::activity::refusal::{Cause, Words, refused};

#[derive(Debug, Clone, Copy, Default)]
struct Now {
    going: usize,
    closed: bool,
}

/// The methods that run, and what goes on after their answer.
#[derive(Debug, Clone)]
pub(crate) struct Work(watch::Sender<Now>);

impl Default for Work {
    fn default() -> Self {
        Self(watch::Sender::new(Now::default()))
    }
}

/// One piece of it. It is over when this is dropped.
#[derive(Debug)]
pub(crate) struct Going(watch::Sender<Now>);

impl Drop for Going {
    fn drop(&mut self) {
        self.0.send_modify(|now| now.going -= 1);
    }
}

impl Work {
    /// `None` when the daemon is going away.
    pub(super) fn begin(&self) -> Option<Going> {
        let begun = self.0.send_if_modified(|now| {
            now.going += usize::from(!now.closed);
            !now.closed
        });
        begun.then(|| Going(self.0.clone()))
    }

    /// For what goes on after work that has begun and is not over yet. That is no new work, so it
    /// begins also when the daemon is going away.
    pub(crate) fn go_on(&self) -> Going {
        self.0.send_modify(|now| now.going += 1);
        Going(self.0.clone())
    }

    /// Makes a change, and tells the state after it, whether its caller waits for that or not.
    /// The end of the daemon waits for it too.
    pub(super) async fn change<T: Send + 'static, E: Words>(
        &self,
        change: impl Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> Answer<T, E> {
        let Some(going) = self.begin() else {
            return Err(Refused::NotDone(NotDone::Stopping));
        };
        let changed = tokio::spawn(async move {
            let _going = going;
            change.await
        });
        let changed = changed
            .await
            .unwrap_or_else(|error| Err(Cause::Unconfirmed.after(error, "the change broke off")));
        changed.map_err(refused)
    }

    /// Nothing begins any more.
    pub(super) fn close(&self) {
        self.0.send_modify(|now| now.closed = true);
    }

    /// Waits for what was begun, and gives up on it after `patience`.
    pub(crate) async fn finish(&self, patience: Duration) {
        self.close();
        let mut now = self.0.subscribe();
        let over = now.wait_for(|now| now.going == 0);
        if tokio::time::timeout(patience, over).await.is_err() {
            let going = self.0.borrow().going;
            tracing::error!(going, "work did not end in time; going away without it");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_end_waits_for_what_was_begun_and_nothing_begins_after_it() {
        let work = Work::default();
        let going = work.begin().unwrap();
        let end = tokio::spawn({
            let work = work.clone();
            async move { work.finish(Duration::from_secs(60)).await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(work.begin().is_none());
        assert!(!end.is_finished());
        let more = work.go_on();
        drop(going);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!end.is_finished());
        drop(more);
        end.await.unwrap();

        let work = Work::default();
        let _endless = work.begin().unwrap();
        work.finish(Duration::from_secs(60)).await;
    }
}
