//! Installed package metadata from the active immutable generation, not a release check.
use super::Source;
use crate::{fs, job::now};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const MANIFEST: &str = "etc/shelllist/application-inventory.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_PACKAGES: usize = 512;

#[derive(Deserialize)]
pub(super) struct Inventory {
    schema_version: u32,
    pub packages: Vec<Package>,
    #[serde(skip)]
    active: std::path::PathBuf,
    #[serde(skip)]
    total: usize,
}
#[derive(Deserialize, serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Package {
    scope: String,
    name: String,
    version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_source: Option<Source>,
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
            && field(&p.scope, 80)
            && p.version.as_deref().is_none_or(|v| field(v, 80))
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
impl Inventory {
    pub(super) fn into_value(self) -> Value {
        json!({"available":true,"active_system":self.active,"observed_at":now(),
            "packages":self.packages,"total":self.total,"error":null})
    }
}

#[cfg(test)]
mod tests {
    use super::{MANIFEST, MAX_BYTES, read};
    use serde_json::json;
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
        let value = read(&active).unwrap().into_value();
        assert_eq!(value["total"], 513);
        assert_eq!(value["packages"].as_array().unwrap().len(), 512);
        assert_eq!(value["active_system"], system.to_str().unwrap());
        assert!(value["packages"][0]["version"].is_null());
        assert!(value.get("latest_version").is_none());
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
        let value = read(root.path()).unwrap().into_value();
        assert_eq!(value["total"], 2);
        assert_eq!(value["packages"][0]["version"], "1.1");
        assert_eq!(value["packages"][1]["version"], "1.2");
    }
}
