//! A subscriber's delta chain. Cursor and collection advance together, before
//! emission: a failed emission is detectable by the next delta's base revision.
use std::collections::HashMap;

use nm_api::clock::{Epoch, Revision};
use nm_api::events::NetworksDelta;
use nm_api::replies::NetworksReply;

use crate::model::NetworkEntry;

#[derive(Default)]
pub(crate) struct NetworkUpdates {
    last: Option<Told>,
}

struct Told {
    epoch: Epoch,
    revision: Revision,
    networks: Vec<NetworkEntry>,
}

impl NetworkUpdates {
    pub(crate) fn project(&mut self, current: &NetworksReply) -> Option<NetworksDelta> {
        // Without a revision for what comes next it begins again, with everything.
        let last = self.last.take().filter(|it| it.revision < Revision::MAX);
        let initial = last.is_none();
        let previous = last.as_ref().map_or(&[][..], |it| &it.networks);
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
            self.last = last;
            return None;
        }
        let base_revision = last.as_ref().map(|it| it.revision);
        let revision = base_revision.and_then(Revision::next);
        let revision = revision.unwrap_or(Revision::FIRST);
        let epoch = last.map_or_else(super::new_epoch, |it| it.epoch);
        self.last = Some(Told {
            epoch: epoch.clone(),
            revision,
            networks: current.networks.clone(),
        });
        Some(NetworksDelta {
            added,
            removed,
            changed,
            snapshot: current.snapshot.clone(),
            initial,
            epoch,
            base_revision,
            revision,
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
    use super::{NetworkUpdates, Revision};

    use crate::model::{
        NetworkSnapshotMetadata, NetworkSnapshotMetadataExt, NetworkSnapshotSource,
    };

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
        assert_eq!(a.base_revision, None);
        assert_eq!(a.revision, Revision::FIRST);
        assert_eq!(a.added[0].key, "a");
        assert!(updates.project(&networks("a", 50)).is_none());
        let mut aged = networks("a", 50);
        aged.networks[0].access_point.last_seen_age_ms = Some(200);
        assert!(updates.project(&aged).is_none());
        let b = updates.project(&networks("a", 60)).unwrap();
        assert_eq!(b.epoch, a.epoch);
        assert!(!b.initial);
        assert_eq!(b.base_revision, Some(a.revision));
        assert_eq!(b.revision.get(), 2);
        assert_eq!(b.changed[0].access_point.strength, 60);
        // Simulate loss of b. The next record cannot be applied to a's revision.
        let c = updates.project(&networks("b", 70)).unwrap();
        assert_eq!(c.base_revision, Some(b.revision));
        assert_eq!(c.revision.get(), 3);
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
        assert_eq!(b.base_revision, None);
        assert_eq!(b.revision, Revision::FIRST);
        assert!(b.initial);
        assert_eq!(b.added[0].key, "b");
        assert!(b.removed.is_empty());
    }
    #[test]
    fn exhausted_cursor_starts_a_new_full_epoch_without_rounding_or_wrapping() {
        let mut updates = NetworkUpdates::default();
        let old = updates.project(&networks("a", 50)).unwrap();
        updates.last.as_mut().unwrap().revision = Revision::MAX;
        let next = updates.project(&networks("a", 50)).unwrap();
        assert_ne!(old.epoch, next.epoch);
        assert!(next.initial);
        assert_eq!(next.base_revision, None);
        assert_eq!(next.revision, Revision::FIRST);
    }
}
