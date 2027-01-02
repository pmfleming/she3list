//! What the worker last found pending, and the one notification about it.
use anyhow::Result;
use shelllist_update_status::{
    Stored as _,
    pending::{FILE_NAME, MAX_BYTES, PendingSet},
};
use std::path::Path;

pub(super) fn read(directory: &Path) -> Result<Option<PendingSet>> {
    shelllist_daemon_core::read_bytes_bounded(&directory.join(FILE_NAME), MAX_BYTES as u64)?
        .map(|bytes| Ok(PendingSet::decode(&bytes)?))
        .transpose()
}

/// "6 updates pending" / "Most behind: sops-nix, 128 days. Also NixOS, Home Manager and 3 more."
pub(super) fn announcement(set: &PendingSet) -> (String, String) {
    let count = set.items.len();
    let summary = if count == 1 {
        "1 update pending".into()
    } else {
        format!("{count} updates pending")
    };
    let Some(first) = set.most_behind() else {
        return (summary, String::new());
    };
    let mut body = match first.behind_days {
        Some(1) => format!("Most behind: {}, 1 day.", first.name),
        Some(days) => format!("Most behind: {}, {days} days.", first.name),
        None => format!("{} has an update.", first.name),
    };
    let others: Vec<&str> = set
        .items
        .iter()
        .filter(|i| i.key != first.key)
        .map(|i| i.name.as_str())
        .collect();
    match others.as_slice() {
        [] => {}
        [one] => body.push_str(&format!(" Also {one}.")),
        [one, two] => body.push_str(&format!(" Also {one} and {two}.")),
        [one, two, rest @ ..] => {
            body.push_str(&format!(" Also {one}, {two} and {} more.", rest.len()))
        }
    }
    (summary, body)
}

#[cfg(test)]
pub(super) mod tests {
    use super::{announcement, read};
    use shelllist_update_status::{
        Stored as _,
        pending::{PendingItem, PendingSet, identity},
    };

    pub(crate) fn set(names: &[(&str, u64)]) -> PendingSet {
        let items: Vec<_> = names
            .iter()
            .map(|(name, days)| PendingItem {
                key: format!("input:{name}"),
                kind: "input".into(),
                name: (*name).into(),
                from: None,
                to: Some("b".into()),
                target: None,
                from_at: None,
                to_at: None,
                channel: "stable".into(),
                behind_days: Some(*days),
                since: None,
            })
            .collect();
        PendingSet {
            schema_version: 1,
            id: identity(&items),
            checked_at: Some(1),
            items,
            waiting: vec![],
            errors: vec![],
        }
    }

    #[test]
    fn the_announcement_names_the_most_behind_item_without_thresholds() {
        let six = set(&[
            ("sops-nix", 128),
            ("NixOS", 112),
            ("Home Manager", 114),
            ("a", 1),
            ("b", 2),
            ("c", 3),
        ]);
        assert_eq!(
            announcement(&six),
            (
                "6 updates pending".into(),
                "Most behind: sops-nix, 128 days. Also NixOS, Home Manager and 3 more.".into()
            )
        );
        assert_eq!(
            announcement(&set(&[("NixOS", 1)])).1,
            "Most behind: NixOS, 1 day."
        );
        let root = tempfile::tempdir().unwrap();
        assert!(read(root.path()).unwrap().is_none());
        std::fs::write(root.path().join("pending.json"), six.encode().unwrap()).unwrap();
        assert_eq!(read(root.path()).unwrap().unwrap(), six);
        std::fs::write(root.path().join("pending.json"), "{").unwrap();
        assert!(read(root.path()).is_err());
    }
}
