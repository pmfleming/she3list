//! Same-process replacement windows inherit a verified launch destination.
//! No class matching, process spawning, or replay after owner restart.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio::time::Instant;

pub(super) const GRACE: Duration = Duration::from_secs(2);
const MAX_HANDOFFS: usize = 128;
const MAX_REPLACEMENTS: u8 = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Handoff {
    pub window: wire::WindowIdentity,
    pub token: String,
    pub process_start: u64,
    pub excluded: Vec<String>,
    pub replacements: u8,
    pub watching: bool,
    #[serde(skip)]
    pub missing_since: Option<Instant>,
}

fn process_start(pid: u32) -> Option<u64> {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()?
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

impl Handoff {
    pub fn prepare(
        loaded: &Loaded,
        request: &Placement,
        snapshot: &compositor::Snapshot,
    ) -> Option<Self> {
        let reservation = &loaded.journal.reservations[&request.lease.request_id];
        // Only fresh launch-created destinations. Existing singleton windows and
        // standard/manual destinations retain their current routing semantics.
        if reservation.request.workspace_id.is_some()
            || reservation.request.purpose != Purpose::Launch
            || loaded.journal.handoffs.len() >= MAX_HANDOFFS
        {
            return None;
        }
        let excluded: Vec<_> = snapshot
            .windows
            .iter()
            .filter(|w| w.pid == request.window.pid && w.address != request.window.address)
            .take(513)
            .map(|w| w.address.clone())
            .collect();
        if excluded.len() > 512 {
            return None;
        }
        Some(Self {
            window: wire::WindowIdentity {
                workspace_id: request.lease.workspace_id,
                ..request.window.clone()
            },
            token: format!(
                "{}handoff-{}",
                super::PIN_PREFIX,
                crate::state::publication::Publication::new().epoch
            ),
            process_start: process_start(request.window.pid)?,
            excluded,
            replacements: 0,
            watching: false,
            missing_since: None,
        })
    }
}

impl Service {
    pub(super) fn wake_after_grace(&self) {
        let changed = self.changed.clone();
        tokio::spawn(async move {
            tokio::time::sleep(GRACE).await;
            changed.notify_one();
        });
    }

    /// Report whether placement changed the snapshot. Unknown
    /// observations abort cleanup; they are not permission to retire or move.
    pub(super) async fn reconcile_handoffs(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
    ) -> Result<bool> {
        let keys: Vec<_> = loaded.journal.handoffs.keys().cloned().collect();
        let events = std::mem::take(&mut *self.handoff_events());
        // Fence all affected observers before any IPC can fail. Draining the
        // event batch must not lose cancellation for later observers on error.
        let mut fenced = false;
        for h in loaded.journal.handoffs.values_mut() {
            if h.watching && events.disturbs(h, snapshot) {
                h.watching = false;
                fenced = true;
            }
        }
        if fenced {
            loaded.save().await?;
        }
        let mut moved = false;
        for key in keys {
            moved |= self
                .reconcile_handoff(loaded, snapshot, &events, key)
                .await?;
        }
        Ok(moved)
    }

    /// Keeps, cancels, or replaces one handoff. Reports whether a replacement
    /// window was moved.
    async fn reconcile_handoff(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        events: &Events,
        key: String,
    ) -> Result<bool> {
        let Some(mut handoff) = loaded.journal.handoffs.get(&key).cloned() else {
            return Ok(false);
        };
        let id = handoff.window.workspace_id;
        if !handoff.watching
            || events.lost
            || events.moved_away(&handoff.window.address, id)
            || process_start(handoff.window.pid) != Some(handoff.process_start)
            || !destination_current(&loaded.journal, &key, id)
        {
            return self.drop_handoff(loaded, &key).await;
        }
        match compositor::pinned_state(
            &self.client,
            &handoff.token,
            &handoff.window.address,
            handoff.window.pid,
            id,
        )
        .await?
        {
            compositor::PinnedState::Present => {
                // Windows observed alongside the predecessor are not its
                // replacement, even if they outlive it (for example dialogs).
                for w in snapshot
                    .windows
                    .iter()
                    .filter(|w| w.pid == handoff.window.pid && w.address != handoff.window.address)
                {
                    if !handoff.excluded.contains(&w.address) {
                        handoff.excluded.push(w.address.clone());
                    }
                }
                if handoff.excluded.len() > 512 {
                    return self.drop_handoff(loaded, &key).await;
                }
                handoff.missing_since = None;
                loaded.journal.handoffs.insert(key, handoff);
                return Ok(false);
            }
            compositor::PinnedState::Moved | compositor::PinnedState::Lost => {
                return self.drop_handoff(loaded, &key).await;
            }
            compositor::PinnedState::Gone => {}
        }
        let since = *handoff.missing_since.get_or_insert_with(|| {
            self.wake_after_grace();
            Instant::now()
        });
        if let Some(stored) = loaded.journal.handoffs.get_mut(&key) {
            stored.missing_since = Some(since);
        }
        if since.elapsed() >= GRACE || handoff.replacements >= MAX_REPLACEMENTS {
            return self.drop_handoff(loaded, &key).await;
        }
        let mut candidates = snapshot.windows.iter().filter(|w| {
            w.mapped
                && w.pid == handoff.window.pid
                && w.workspace.id.is_some_and(|id| id > 0)
                && !handoff.excluded.contains(&w.address)
        });
        let candidate = match (candidates.next(), candidates.next()) {
            (None, _) => {
                loaded.journal.handoffs.insert(key, handoff);
                return Ok(false);
            }
            (Some(candidate), None) if !events.moved_away(&candidate.address, id) => candidate,
            // Multiple new windows are ambiguous. Never guess by class/title.
            _ => return self.drop_handoff(loaded, &key).await,
        };
        let monitor = &loaded.journal.entries[&id].monitor;
        let expression = compositor::replace_pinned(
            &handoff.token,
            &handoff.window.address,
            candidate,
            id,
            monitor,
        )?;
        // Durable admission before dispatch. A crash or uncertain reply
        // fences this observer, rather than replaying a window move.
        if let Some(stored) = loaded.journal.handoffs.get_mut(&key) {
            stored.watching = false;
        }
        loaded.save().await?;
        if compositor::execute(&self.client, &expression)
            .await
            .is_err()
        {
            return self.drop_handoff(loaded, &key).await;
        }
        handoff.window.address = candidate.address.clone();
        handoff.replacements += 1;
        handoff.missing_since = None;
        loaded.journal.handoffs.insert(key, handoff);
        loaded.save().await?;
        Ok(true)
    }

    async fn drop_handoff(&self, loaded: &mut Loaded, key: &str) -> Result<bool> {
        self.cancel_handoff(loaded, key).await?;
        Ok(false)
    }

    pub(super) async fn cancel_handoff(&self, loaded: &mut Loaded, key: &str) -> Result<()> {
        if let Some(handoff) = loaded.journal.handoffs.get_mut(key) {
            handoff.watching = false;
            let token = handoff.token.clone();
            loaded.save().await?;
            compositor::execute(&self.client, &compositor::release_window(&token)?).await?;
            loaded.journal.handoffs.remove(key);
            loaded.save().await?;
        }
        Ok(())
    }
}

pub(super) type EmptySince = BTreeMap<i64, Instant>;

#[derive(Default)]
pub(super) struct Events {
    moved: std::collections::BTreeSet<(String, Option<i64>)>,
    lost: bool,
}

impl Service {
    fn handoff_events(&self) -> std::sync::MutexGuard<'_, Events> {
        self.handoff_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Synchronous bounded intake: never block compositor event intake on IPC.
    pub(crate) fn handoff_event(&self, event: &shelllist_hyprland::Event) {
        use shelllist_hyprland::{CompositorEvent, Event};
        let mut events = self.handoff_events();
        match event {
            Event::Disconnected(_)
            | Event::ConnectFailed(_)
            | Event::SessionGone { .. }
            | Event::Lagged
            | Event::Compositor(
                CompositorEvent::ConfigReloaded
                | CompositorEvent::WorkspaceIdChanged
                | CompositorEvent::Malformed { .. },
            ) => events.lost = true,
            Event::Compositor(CompositorEvent::WindowMoved { address, workspace }) => {
                if events.moved.len() < 512 {
                    // A numberless or special destination can never equal a
                    // numbered handoff destination. Keep the move even if the
                    // window returns or closes before the next snapshot.
                    let destination = workspace.id.filter(|id| *id > 0 && !workspace.special);
                    events.moved.insert((address.to_string(), destination));
                } else {
                    events.lost = true;
                }
            }
            _ => {}
        }
    }
}

/// The handoff's destination is still the reserved generation and is not closing.
fn destination_current(journal: &Journal, key: &str, id: i64) -> bool {
    let generation = journal
        .reservations
        .get(key)
        .map(|reservation| &reservation.lease.generation);
    journal
        .entries
        .get(&id)
        .is_some_and(|entry| Some(&entry.generation) == generation)
        && !journal
            .closes
            .values()
            .any(|c| c.request.context.workspace_id == id)
}

impl Events {
    fn moved_away(&self, address: &str, id: i64) -> bool {
        self.moved
            .iter()
            .any(|(moved, workspace)| moved == address && *workspace != Some(id))
    }

    /// Event loss, or a move of the handoff's window or a sibling of its process.
    fn disturbs(&self, handoff: &Handoff, snapshot: &compositor::Snapshot) -> bool {
        let window = &handoff.window;
        self.lost
            || self.moved.iter().any(|(address, workspace)| {
                *workspace != Some(window.workspace_id)
                    && (address == &window.address
                        || snapshot
                            .windows
                            .iter()
                            .any(|w| &w.address == address && w.pid == window.pid))
            })
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;
    use shelllist_hyprland::{CompositorEvent, Event};
    #[test]
    fn malformed_moves_and_event_loss_cancel_handoffs_but_special_moves_are_valid() {
        let service = Service::default();
        service.handoff_event(&Event::Compositor(CompositorEvent::parse(
            "movewindowv2>>123,special:probe,display,name",
        )));
        assert!(!service.handoff_events().lost);
        assert!(
            service
                .handoff_events()
                .moved
                .contains(&("0x123".into(), None))
        );
        service.handoff_event(&Event::Compositor(CompositorEvent::parse(
            "movewindowv2>>123,3,name,with,commas",
        )));
        assert!(
            service
                .handoff_events()
                .moved
                .contains(&("0x123".into(), Some(3)))
        );
        for event in [
            Event::Lagged,
            Event::Compositor(CompositorEvent::parse("movewindowv2>>123,broken")),
            Event::Compositor(CompositorEvent::WorkspaceIdChanged),
        ] {
            service.handoff_events().lost = false;
            service.handoff_event(&event);
            assert!(service.handoff_events().lost);
        }
    }
}
