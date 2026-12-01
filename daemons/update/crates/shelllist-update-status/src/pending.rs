//! The pending update set the background check last saw. Display only: the
//! worker recomputes the set before any update and refuses a stale request.
use crate::InvalidRecord;
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "pending.json";
pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_BYTES: usize = 128 * 1024;
const MAX_ITEMS: usize = 256;

/// One item an update would advance: a base input, a policy package or an AI tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingItem {
    /// `input:NAME`, `package:NAME` or `tool:NAME`; stable across checks.
    pub key: String,
    pub kind: String,
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Exact target when the display version alone does not identify it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Commit dates, for base inputs.
    #[serde(default)]
    pub from_at: Option<u64>,
    #[serde(default)]
    pub to_at: Option<u64>,
    /// `stable`, `unstable`, a package source name or `provider`.
    pub channel: String,
    /// Plain count of days behind; no thresholds.
    pub behind_days: Option<u64>,
    /// When the check first saw the newer version, for undated versions.
    pub since: Option<u64>,
}

/// A newer version still inside its waiting period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingItem {
    pub key: String,
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub eligible_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind_days: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSet {
    pub schema_version: u32,
    /// Identity of `items` (keys and target versions), empty when nothing is pending.
    pub id: String,
    pub checked_at: Option<u64>,
    /// Largest day count first.
    pub items: Vec<PendingItem>,
    pub waiting: Vec<WaitingItem>,
    /// Sources the check could not read; their items may be missing.
    pub errors: Vec<String>,
}

/// Non-empty bounded display text without control characters.
fn field(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
fn optional(value: Option<&str>, max: usize) -> bool {
    value.is_none_or(|v| field(v, max))
}
impl PendingItem {
    fn valid(&self) -> bool {
        field(&self.key, 200)
            && field(&self.kind, 40)
            && field(&self.name, 160)
            && field(&self.channel, 80)
            && optional(self.from.as_deref(), 160)
            && optional(self.to.as_deref(), 160)
            && optional(self.target.as_deref(), 512)
    }
}
impl WaitingItem {
    fn valid(&self) -> bool {
        field(&self.key, 200)
            && field(&self.name, 160)
            && optional(self.from.as_deref(), 160)
            && optional(self.to.as_deref(), 160)
            && optional(self.channel.as_deref(), 80)
    }
}

impl PendingSet {
    const WIRE: crate::WireFormat<Self> = crate::WireFormat {
        limit: MAX_BYTES,
        oversized: "Pending update set exceeds size limit",
        malformed: "Malformed pending update set",
        encoding: "Cannot encode pending update set",
        validate: Self::validate,
    };
    pub fn validate(&self) -> Result<(), InvalidRecord> {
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
        if !self.items.iter().all(PendingItem::valid)
            || !self.waiting.iter().all(WaitingItem::valid)
        {
            return reject("Invalid pending update item");
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, InvalidRecord> {
        Self::WIRE.decode(bytes)
    }
    pub fn encode(&self) -> Result<Vec<u8>, InvalidRecord> {
        Self::WIRE.encode(self)
    }
    pub fn most_behind(&self) -> Option<&PendingItem> {
        self.items.iter().max_by_key(|i| i.behind_days)
    }
    /// The one-line summary shared by the tray, notification and panel.
    pub fn summary(&self) -> String {
        match (self.items.len(), self.most_behind()) {
            (0, _) | (_, None) => "Nothing pending".into(),
            (count, Some(item)) => match item.behind_days {
                Some(days) => format!("{count} pending · most behind {days} d"),
                None => format!("{count} pending"),
            },
        }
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
    use super::{PendingItem, PendingSet, SCHEMA_VERSION, identity};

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
        assert_eq!(set.summary(), "2 pending · most behind 9 d");
        let mut forged = set.clone();
        forged.id = "0".repeat(16);
        assert!(forged.encode().is_err());
        let mut bad = set;
        bad.items[0].name = "line\nbreak".into();
        bad.id = identity(&bad.items);
        assert!(bad.encode().is_err());
    }
}
