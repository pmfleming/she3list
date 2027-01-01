//! For what works inside a daemon: which state is another one. Who wants to know what it is
//! now reads it from the store, so nothing is lost when several come at once.
use std::collections::BTreeMap;

use tokio::sync::watch;

pub(super) struct Counts(BTreeMap<&'static str, watch::Sender<u64>>);

impl Counts {
    pub(super) fn of(streams: impl Iterator<Item = &'static str>) -> Self {
        Self(streams.map(|name| (name, watch::Sender::new(0))).collect())
    }

    pub(super) fn count(&self, stream: &str) {
        self.0[stream].send_modify(|count| *count += 1);
    }

    pub(super) fn listen(&self, streams: &[&'static str]) -> Changes {
        let listen = |name: &&'static str| (*name, self.0[name].subscribe());
        Changes(streams.iter().map(listen).collect())
    }
}

/// The states that changed since this was made, or since it was last asked.
pub(crate) struct Changes(Vec<(&'static str, watch::Receiver<u64>)>);

impl Changes {
    /// The name of one that has changed. It may be dropped while it waits.
    pub(crate) async fn next(&mut self) -> &'static str {
        let changed = self.0.iter_mut().map(|(name, count)| {
            Box::pin(async move {
                if count.changed().await.is_err() {
                    // The store is gone, and with it every change.
                    std::future::pending::<()>().await;
                }
                *name
            })
        });
        futures::future::select_all(changed).await.0
    }
}
