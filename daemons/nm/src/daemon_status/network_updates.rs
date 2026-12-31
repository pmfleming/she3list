//! A subscriber's delta chain. Cursor and collection advance together, before
//! emission: a failed emission is detectable by the next delta's base revision.
use std::collections::HashMap;

use nm_api::events::NetworksDelta;
use nm_api::replies::NetworksReply;

use crate::model::NetworkEntry;

pub(crate) const MAX_REVISION: u64 = (1_u64 << 53) - 1;

pub(crate) struct NetworkUpdates {
    epoch: String,
    revision: u64,
    last: Option<Vec<NetworkEntry>>,
}
impl Default for NetworkUpdates {
    fn default() -> Self {
        Self {
            epoch: uuid::Uuid::new_v4().to_string(),
            revision: 0,
            last: None,
        }
    }
}
impl NetworkUpdates {
    pub(crate) fn project(&mut self, current: &NetworksReply) -> Option<NetworksDelta> {
        // Never wrap or publish an integer that QML cannot represent exactly.
        if self.revision == MAX_REVISION {
            *self = Self::default();
        }
        let initial = self.last.is_none();
        let previous = self.last.as_deref().unwrap_or_default();
        let (before, now) = (by_key(previous), by_key(&current.networks));
        let added = only(&current.networks, |network| {
            !before.contains_key(network.key.as_str())
        });
        let changed = only(&current.networks, |network| {
            before
                .get(network.key.as_str())
                .is_some_and(|previous| has_changed(previous, network))
        });
        let removed = only(previous, |network| !now.contains_key(network.key.as_str()));
        if !initial && added.is_empty() && removed.is_empty() && changed.is_empty() {
            return None;
        }
        let base_revision = self.revision;
        self.revision += 1;
        self.last = Some(current.networks.clone());
        Some(NetworksDelta {
            added,
            removed,
            changed,
            snapshot: current.snapshot.clone(),
            initial,
            epoch: self.epoch.clone(),
            base_revision,
            revision: self.revision,
        })
    }
}

fn by_key(networks: &[NetworkEntry]) -> HashMap<&str, &NetworkEntry> {
    networks
        .iter()
        .map(|network| (network.key.as_str(), network))
        .collect()
}

fn only(networks: &[NetworkEntry], wanted: impl Fn(&NetworkEntry) -> bool) -> Vec<NetworkEntry> {
    networks
        .iter()
        .filter(|network| wanted(network))
        .cloned()
        .collect()
}

/// Whether more of a network changed than how long ago it was seen.
fn has_changed(previous: &NetworkEntry, current: &NetworkEntry) -> bool {
    if previous == current {
        return false;
    }
    let mut aged = previous.clone();
    aged.access_point.last_seen_age_ms = current.access_point.last_seen_age_ms;
    for (aged, current) in aged.access_points.iter_mut().zip(&current.access_points) {
        aged.last_seen_age_ms = current.last_seen_age_ms;
    }
    aged != *current
}

#[cfg(test)]
mod tests {
    use super::{MAX_REVISION, NetworkUpdates};
    use crate::daemon_status::{SharedPayloads, SubscriptionState};
    use crate::model::{
        NetworkSnapshotMetadata, NetworkSnapshotMetadataExt, NetworkSnapshotSource,
    };
    use crate::protocol::Stream;
    use crate::test_support::messages::{self, network};
    use nm_api::replies::NetworksReply;
    fn networks(key: &str, strength: u8) -> NetworksReply {
        messages::networks(vec![network(key, strength)])
    }
    #[test]
    fn initial_and_delta_share_a_cursor_and_unchanged_reads_do_not_advance_it() {
        let mut updates = NetworkUpdates::default();
        let a = updates.project(&networks("a", 50)).unwrap();
        assert!(a.initial);
        assert_eq!(a.base_revision, 0);
        assert_eq!(a.revision, 1);
        assert_eq!(a.added[0].key, "a");
        assert!(updates.project(&networks("a", 50)).is_none());
        let mut aged = networks("a", 50);
        aged.networks[0].access_point.last_seen_age_ms = Some(200);
        assert!(updates.project(&aged).is_none());
        let b = updates.project(&networks("a", 60)).unwrap();
        assert_eq!(b.epoch, a.epoch);
        assert!(!b.initial);
        assert_eq!(b.base_revision, a.revision);
        assert_eq!(b.revision, 2);
        assert_eq!(b.changed[0].access_point.strength, 60);
        // Simulate loss of b. The next record cannot be applied to a's revision.
        let c = updates.project(&networks("b", 70)).unwrap();
        assert_eq!(c.base_revision, 2);
        assert_eq!(c.revision, 3);
        assert_eq!(c.removed[0].key, "a");
        assert_eq!(c.added[0].key, "b");

        let mut next =
            messages::networks(vec![network("z", 10), network("b", 80), network("a", 20)]);
        next.snapshot = NetworkSnapshotMetadata::live(NetworkSnapshotSource::Scan);
        let [z, b, a] = &next.networks[..] else {
            unreachable!()
        };
        let delta = updates.project(&next).unwrap();
        assert_eq!(delta.added, [z.clone(), a.clone()]);
        assert_eq!(delta.changed, std::slice::from_ref(b));
        assert!(delta.removed.is_empty());
        assert_eq!(delta.snapshot, next.snapshot);
        assert!(updates.project(&next).is_none());
        let empty = updates.project(&messages::networks(vec![])).unwrap();
        assert_eq!(empty.removed, next.networks);
    }
    #[test]
    fn replacement_and_other_subscribers_have_independent_full_baselines() {
        let mut old = NetworkUpdates::default();
        let a = old.project(&networks("a", 50)).unwrap();
        old.project(&networks("b", 60));
        let mut fresh = NetworkUpdates::default();
        let b = fresh.project(&networks("b", 60)).unwrap();
        assert_ne!(a.epoch, b.epoch);
        assert_eq!(b.base_revision, 0);
        assert_eq!(b.revision, 1);
        assert!(b.initial);
        assert_eq!(b.added[0].key, "b");
        assert!(b.removed.is_empty());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn real_dbus_emission_preserves_subscription_cursor_and_replacement_baseline() {
        let (emitter, mut events, _server) = crate::test_support::p2p_signal_capture().await;
        let mut first = SubscriptionState::new(
            "first".into(),
            Some("owner-a".into()),
            vec![Stream::WifiNetworks],
            emitter.clone().into(),
        );
        for (key, strength) in [("a", 50), ("a", 60), ("b", 70)] {
            first.emit_changes(&SharedPayloads {
                networks: Some(networks(key, strength)),
                ..Default::default()
            });
        }
        let mut replacement = SubscriptionState::new(
            "replacement".into(),
            Some("owner-b".into()),
            vec![Stream::WifiNetworks],
            emitter.into(),
        );
        replacement.emit_changes(&SharedPayloads {
            networks: Some(networks("b", 70)),
            ..Default::default()
        });
        let received = crate::test_support::next_events(&mut events, "wifi.networks", 4).await;
        for (index, value) in received[..3].iter().enumerate() {
            assert_eq!(value["subscription_id"], "first");
            assert_eq!(value["data"]["base_revision"], index);
            assert_eq!(value["data"]["revision"], index + 1);
            assert_eq!(value["data"]["epoch"], received[0]["data"]["epoch"]);
        }
        assert_eq!(received[3]["subscription_id"], "replacement");
        assert_eq!(received[3]["data"]["initial"], true);
        assert_eq!(received[3]["data"]["base_revision"], 0);
        assert_eq!(received[3]["data"]["revision"], 1);
        assert_ne!(received[3]["data"]["epoch"], received[0]["data"]["epoch"]);
        assert_eq!(received[3]["data"]["added"][0]["key"], "b");
    }

    #[test]
    fn exhausted_cursor_starts_a_new_full_epoch_without_rounding_or_wrapping() {
        let mut updates = NetworkUpdates::default();
        let old = updates.project(&networks("a", 50)).unwrap();
        updates.revision = MAX_REVISION;
        let next = updates.project(&networks("a", 50)).unwrap();
        assert_ne!(old.epoch, next.epoch);
        assert!(next.initial);
        assert_eq!(next.base_revision, 0);
        assert_eq!(next.revision, 1);
    }
}
