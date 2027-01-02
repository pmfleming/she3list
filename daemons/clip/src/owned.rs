//! What belongs to a caller: edits, paste sessions and the permission to wipe. Another caller
//! is told that there is no such thing, and it ends with the connection of its owner.
use std::collections::HashMap;

pub(crate) trait Owned {
    fn owner(&self) -> &str;
}

/// Remove and return the lease only if `owner` holds it; foreign leases stay.
pub(crate) fn take_owned<V: Owned>(
    leases: &mut HashMap<String, V>,
    id: &str,
    owner: &str,
) -> Option<V> {
    leases
        .get(id)
        .is_some_and(|lease| lease.owner() == owner)
        .then(|| leases.remove(id))
        .flatten()
}

/// Drop every lease held by `owner`.
pub(crate) fn release_owned<V: Owned>(leases: &mut HashMap<String, V>, owner: &str) {
    leases.retain(|_, lease| lease.owner() != owner);
}
