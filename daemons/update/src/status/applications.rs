//! Installed package metadata from the active immutable generation, not a release check.
use crate::{
    application_releases::{self, Source},
    config::Config,
    fs,
    job::now,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Read, path::Path};

const MANIFEST: &str = "etc/shelllist/application-inventory.json";
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_PACKAGES: usize = 512;

#[derive(Deserialize)]
struct Inventory {
    schema_version: u32,
    packages: Vec<Package>,
}
#[derive(Deserialize, serde::Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Package {
    scope: String,
    name: String,
    version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_source: Option<Source>,
}
fn field(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
pub(crate) fn read(active: &Path) -> Result<Value> {
    let active = std::fs::canonicalize(active).context("Resolve active system")?;
    // NixOS etc entries are symlinks into the store. Resolve once, then use the
    // regular-file reader (no FIFO/device or last-component symlink following).
    let manifest = std::fs::canonicalize(active.join(MANIFEST))
        .context("Active generation has no application inventory")?;
    let mut bytes = Vec::new();
    fs::open_regular(&manifest)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Application inventory exceeds 1 MiB"
    );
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
    let total = inventory.packages.len();
    inventory.packages.truncate(MAX_PACKAGES);
    Ok(
        json!({"available":true,"active_system":active,"observed_at":now(),
        "packages":inventory.packages,"total":total,"error":null}),
    )
}
pub(crate) fn report(config: &Config) -> Value {
    let mut value = read(&config.active_system).unwrap_or_else(|error| json!({"available":false,
        "active_system":null,"observed_at":null,"packages":[],"total":0,"error":format!("{error:#}")}));
    application_releases::decorate(config, &mut value);
    value
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let value = read(&active).unwrap();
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
        let value = read(root.path()).unwrap();
        assert_eq!(value["total"], 2);
        assert_eq!(value["packages"][0]["version"], "1.1");
        assert_eq!(value["packages"][1]["version"], "1.2");
    }
}
