//! Caller-scoped leases: edits, wipe challenges and paste sessions belong to
//! the owner that created them, and `None` is the unowned (direct) caller.
use std::collections::HashMap;

pub(crate) trait Owned {
    fn owner(&self) -> Option<&str>;
}

/// Remove and return the lease only if `owner` holds it; foreign leases stay.
pub(crate) fn take_owned<V: Owned>(
    leases: &mut HashMap<String, V>,
    id: &str,
    owner: Option<&str>,
) -> Option<V> {
    leases
        .get(id)
        .is_some_and(|lease| lease.owner() == owner)
        .then(|| leases.remove(id))
        .flatten()
}

/// Drop every lease held by `owner`.
pub(crate) fn release_owned<V: Owned>(leases: &mut HashMap<String, V>, owner: &str) {
    leases.retain(|_, lease| lease.owner() != Some(owner));
}

/// Owners holding at least one lease (with repeats).
pub(crate) fn lease_owners<V: Owned>(leases: &HashMap<String, V>) -> impl Iterator<Item = String> {
    leases
        .values()
        .filter_map(|lease| lease.owner().map(str::to_owned))
}
