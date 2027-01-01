//! Installed package metadata from the active immutable generation, not a release check.
use super::Source;
use crate::fs;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::Path;
use update_api::software;

const MANIFEST: &str = "etc/shelllist/application-inventory.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_PACKAGES: usize = 512;

#[derive(Deserialize)]
pub(super) struct Inventory {
    schema_version: u32,
    pub packages: Vec<Package>,
    #[serde(skip)]
    pub(super) active: std::path::PathBuf,
    #[serde(skip)]
    pub(super) total: usize,
}
#[derive(Deserialize, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(default)]
pub(crate) struct Package {
    pub scope: String,
    pub name: String,
    pub version: Option<String>,
    pub package_id: Option<String>,
    pub store_path: Option<String>,
    pub desktop_ids: Vec<String>,
    pub kind: Option<String>,
    pub vendor_tool: Option<String>,
    pub update_route: Option<String>,
    pub channel: Option<String>,
    /// Where it is made, for what is made here.
    pub local_repo: Option<String>,
    pub release_source: Option<Source>,
}
impl Package {
    pub fn shown(self) -> software::Package {
        software::Package {
            scope: self.scope,
            name: self.name,
            version: self.version,
            package_id: self.package_id,
            store_path: self.store_path,
            desktop_ids: self.desktop_ids,
            kind: self.kind,
            vendor_tool: self.vendor_tool,
            update_route: self.update_route,
            channel: self.channel,
        }
    }
}
/// What was installed with a system, also with one from before some of it was written down.
/// `None`: nothing was.
pub(crate) fn recorded(system: &Path) -> Option<Vec<Package>> {
    #[derive(Deserialize)]
    struct Recorded {
        packages: Vec<Package>,
    }
    let recorded: Recorded = crate::generations::document(system, MANIFEST).ok()?;
    Some(recorded.packages)
}
fn field(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
pub(super) fn read(active: &Path) -> Result<Inventory> {
    let active = std::fs::canonicalize(active).context("Resolve active system")?;
    // NixOS etc entries are symlinks into the store. Resolve once, then use the
    // regular-file reader (no FIFO/device or last-component symlink following).
    let manifest = std::fs::canonicalize(active.join(MANIFEST))
        .context("Active generation has no application inventory")?;
    let bytes = fs::read_bounded(&manifest, MAX_BYTES, "Application inventory exceeds 1 MiB")?;
    let mut inventory: Inventory = serde_json::from_slice(&bytes)?;
    ensure!(
        inventory.schema_version == 1 && inventory.packages.len() <= 4096,
        "Invalid application inventory schema or count"
    );
    ensure!(
        inventory.packages.iter().all(|p| field(&p.name, 160)
            && p.package_id.as_deref().is_none_or(|v| field(v, 256))
            && field(&p.scope, 80)
            && p.version.as_deref().is_none_or(|v| field(v, 80))
            && p.store_path.as_deref().is_none_or(|v| field(v, 512)
                && v.starts_with("/nix/store/")
                && !v[11..].is_empty()
                && !v[11..].contains('/'))
            && p.desktop_ids.len() <= 32
            && p.desktop_ids
                .iter()
                .all(|v| field(v, 160) && v.ends_with(".desktop") && !v.contains('/'))
            && p.kind
                .as_deref()
                .is_none_or(|v| matches!(v, "command-line" | "system" | "local-helper"))
            && p.vendor_tool
                .as_deref()
                .is_none_or(|v| matches!(v, "claude" | "codex" | "antigravity" | "pi" | "t3"))
            && p.update_route.as_deref().is_none_or(|v| matches!(
                v,
                "nixos" | "vendor" | "self-updater" | "local" | "unknown"
            ))
            && p.channel.as_deref().is_none_or(|v| field(v, 80))
            && p.release_source.as_ref().is_none_or(Source::validate)),
        "Invalid application package metadata"
    );
    inventory.packages.sort();
    inventory.packages.dedup();
    inventory.total = inventory.packages.len();
    inventory.packages.truncate(MAX_PACKAGES);
    inventory.active = active;
    Ok(inventory)
}
#[cfg(test)]
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_types,
    reason = "Nix writes the inventory as JSON"
)]
mod tests {
    use super::{MANIFEST, MAX_BYTES, read, software};
    use serde_json::json;
    #[test]
    fn catalog_identity_metadata_is_preserved_and_validated() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("etc/shelllist")).unwrap();
        let package = json!({"scope":"system","name":"editor","version":"1.0",
            "store_path":"/nix/store/abc-editor-1.0","desktop_ids":["editor.desktop"],
            "kind":"command-line","vendor_tool":"codex"});
        let write = |package| {
            std::fs::write(
                root.path().join(MANIFEST),
                json!({"schema_version":1,"packages":[package]}).to_string(),
            )
            .unwrap()
        };
        write(package.clone());
        assert_eq!(
            read(root.path()).unwrap().packages.remove(0).shown(),
            software::Package {
                scope: "system".into(),
                name: "editor".into(),
                version: Some("1.0".into()),
                store_path: Some("/nix/store/abc-editor-1.0".into()),
                desktop_ids: vec!["editor.desktop".into()],
                kind: Some("command-line".into()),
                vendor_tool: Some("codex".into()),
                ..software::Package::default()
            }
        );
        for (field, value) in [
            ("store_path", json!("/tmp/editor")),
            ("store_path", json!("/nix/store/")),
            ("desktop_ids", json!(["../editor.desktop"])),
            ("kind", json!("guessed")),
            ("vendor_tool", json!("unknown")),
        ] {
            let mut invalid = package.clone();
            invalid[field] = value;
            write(invalid);
            assert!(read(root.path()).is_err(), "accepted invalid {field}");
        }
    }
    #[test]
    fn reads_only_active_generation_metadata_and_bounds_partial_coverage() {
        let root = tempfile::tempdir().unwrap();
        let system = root.path().join("system");
        std::fs::create_dir_all(system.join("etc/shelllist")).unwrap();
        let manifest = root.path().join("manifest.json");
        std::os::unix::fs::symlink(&manifest, system.join(MANIFEST)).unwrap();
        let active = root.path().join("active");
        std::os::unix::fs::symlink(&system, &active).unwrap();
        let packages: Vec<_> = (0..513)
            .map(|i| json!({"scope":"system","name":format!("app-{i:04}"),"version":null}))
            .collect();
        std::fs::write(
            &manifest,
            json!({"schema_version":1,"packages":packages}).to_string(),
        )
        .unwrap();
        let inventory = read(&active).unwrap();
        assert_eq!(inventory.total, 513);
        assert_eq!(inventory.packages.len(), 512);
        assert_eq!(inventory.active, system);
        assert!(inventory.packages[0].version.is_none());
        assert_eq!(
            std::fs::read(&manifest).unwrap(),
            json!({"schema_version":1,"packages":packages})
                .to_string()
                .as_bytes()
        );
    }
    #[test]
    fn missing_malformed_and_oversized_inventory_never_become_empty_success() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("etc/shelllist")).unwrap();
        assert!(read(root.path()).is_err());
        let path = root.path().join(MANIFEST);
        for bytes in [
            b"invalid".to_vec(),
            json!({"schema_version":2,"packages":[]}).to_string().into_bytes(),
            json!({"schema_version":1,"packages":[{"scope":"system","name":"bad\nname","version":"1"}]}).to_string().into_bytes(),
            vec![b' '; MAX_BYTES as usize + 1],
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(read(root.path()).is_err());
        }
        std::fs::write(
            &path,
            json!({"schema_version":1,"packages":[
                {"scope":"user:test","name":"editor","version":"1.2"},
                {"scope":"system","name":"editor","version":"1.1"},
                {"scope":"system","name":"editor","version":"1.1"}
            ]})
            .to_string(),
        )
        .unwrap();
        let inventory = read(root.path()).unwrap();
        assert_eq!(inventory.total, 2);
        assert_eq!(inventory.packages[0].version.as_deref(), Some("1.1"));
        assert_eq!(inventory.packages[1].version.as_deref(), Some("1.2"));
    }
}
