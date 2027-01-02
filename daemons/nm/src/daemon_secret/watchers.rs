//! Who is asked for secrets: every connection that watches `wifi.secret`.
use std::sync::{Arc, LazyLock};

use nm_api::events::{SecretEvent, SecretPrompt};
use tokio::sync::broadcast;

use super::{prompt_of, with_pending_registry};

/// What a watch may be behind before it is told that it missed something, and begins again.
const BACKLOG: usize = 64;

/// Outside the registry: what happens to a prompt is told while that is locked.
static EVENTS: LazyLock<broadcast::Sender<Arc<SecretEvent>>> =
    LazyLock::new(|| broadcast::channel(BACKLOG).0);

pub(super) fn tell(event: SecretEvent) {
    let _ = EVENTS.send(Arc::new(event));
}

/// One watch. While it is there its connection is asked, and when its last one goes, it is
/// not asked any more.
pub(crate) struct Watching {
    owner: String,
    pub(crate) events: broadcast::Receiver<Arc<SecretEvent>>,
}

/// Gives what `owner` was asked before and can still answer.
pub(crate) fn watch(owner: &str) -> (Vec<SecretPrompt>, Watching) {
    // In one go: a prompt is either open by now, or its event is still to come.
    with_pending_registry(|registry| {
        registry.watchers.push(owner.into());
        let asked = registry.requests.values();
        let mut open: Vec<_> = asked
            .filter(|entry| entry.owners.contains(owner) && entry.request.live())
            .map(|entry| prompt_of(&entry.request))
            .collect();
        open.sort_by(|one, other| one.request_id.cmp(&other.request_id));
        let watching = Watching {
            owner: owner.into(),
            events: EVENTS.subscribe(),
        };
        (open, watching)
    })
}

impl Drop for Watching {
    fn drop(&mut self) {
        with_pending_registry(|registry| {
            let found = registry.watchers.iter().position(|it| *it == self.owner);
            if let Some(found) = found {
                registry.watchers.swap_remove(found);
            }
        });
    }
}
