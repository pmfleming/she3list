//! The updates that the background check last found. To be shown only: the worker finds them
//! out again before an update, and refuses what is not pending any more.
use crate::{InvalidRecord, Stored};
pub use update_api::pending::{PendingItem, PendingSet, Plan, WaitingItem, valid_plan};

pub const FILE_NAME: &str = "pending.json";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_BYTES: usize = 128 * 1024;
const MAX_ITEMS: usize = 256;

/// Non-empty bounded display text without control characters.
fn field(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
fn optional(value: Option<&str>, max: usize) -> bool {
    value.is_none_or(|v| field(v, max))
}
fn valid_item(item: &PendingItem) -> bool {
    field(&item.key, 200)
        && field(&item.kind, 40)
        && field(&item.name, 160)
        && field(&item.channel, 80)
        && optional(item.from.as_deref(), 160)
        && optional(item.to.as_deref(), 160)
        && optional(item.target.as_deref(), 512)
}
fn valid_waiting(item: &WaitingItem) -> bool {
    field(&item.key, 200)
        && field(&item.name, 160)
        && optional(item.from.as_deref(), 160)
        && optional(item.to.as_deref(), 160)
        && optional(item.channel.as_deref(), 80)
}

impl Stored for PendingSet {
    const WHAT: &'static str = "pending update set";
    const MAX_BYTES: usize = MAX_BYTES;

    fn validate(&self) -> Result<(), InvalidRecord> {
        let reject = |message: &str| Err(InvalidRecord(message.into()));
        if self.schema_version != SCHEMA_VERSION {
            return reject("Unsupported pending update schema version");
        }
        if self.items.len() > MAX_ITEMS || self.waiting.len() > MAX_ITEMS || self.errors.len() > 64
        {
            return reject("Pending update set is too large");
        }
        if self.id != identity(&self.items) {
            return reject("Pending update identity does not match its items");
        }
        if !self.items.iter().all(valid_item) || !self.waiting.iter().all(valid_waiting) {
            return reject("Invalid pending update item");
        }
        Ok(())
    }
}

/// One line for a notification.
#[must_use]
pub fn summary(set: &PendingSet) -> String {
    match (set.items.len(), set.most_behind()) {
        (0, _) | (_, None) => "Nothing pending".into(),
        (count, Some(item)) => match item.behind_days {
            Some(days) => format!("{count} pending · most behind {days} d"),
            None => format!("{count} pending"),
        },
    }
}

/// Order-independent identity of the item keys and their target versions.
pub fn identity(items: &[PendingItem]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut keys: Vec<_> = items
        .iter()
        .map(|i| {
            format!(
                "{}={}",
                i.key,
                i.target.as_deref().or(i.to.as_deref()).unwrap_or("")
            )
        })
        .collect();
    keys.sort();
    // FNV-1a over the canonical form: display identity, not authorization.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in keys.join("\n").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::{PendingItem, PendingSet, SCHEMA_VERSION, identity, summary};
    use crate::Stored;

    fn item(key: &str, days: u64) -> PendingItem {
        PendingItem {
            key: key.into(),
            kind: "input".into(),
            name: key.into(),
            from: Some("a".into()),
            to: Some("b".into()),
            target: None,
            channel: "stable".into(),
            behind_days: Some(days),
            from_at: None,
            to_at: None,
            since: None,
        }
    }

    #[test]
    fn identity_is_order_independent_and_names_the_target_versions() {
        let (a, b) = (item("input:a", 3), item("tool:b", 9));
        assert_eq!(
            identity(&[a.clone(), b.clone()]),
            identity(&[b.clone(), a.clone()])
        );
        assert_eq!(identity(&[]), "");
        let mut moved = b.clone();
        moved.to = Some("c".into());
        assert_ne!(
            identity(&[a.clone(), b.clone()]),
            identity(&[a.clone(), moved])
        );
        let set = PendingSet {
            schema_version: SCHEMA_VERSION,
            id: identity(&[a.clone(), b.clone()]),
            checked_at: Some(1),
            items: vec![b, a],
            waiting: vec![],
            errors: vec![],
        };
        assert_eq!(PendingSet::decode(&set.encode().unwrap()).unwrap(), set);
        assert_eq!(summary(&set), "2 pending · most behind 9 d");
        let mut forged = set.clone();
        forged.id = "0".repeat(16);
        assert!(forged.encode().is_err());
        let mut bad = set;
        bad.items[0].name = "line\nbreak".into();
        bad.id = identity(&bad.items);
        assert!(bad.encode().is_err());
    }
}
