//! Durable source observations; deployment approval never owns these clocks.
use crate::{
    config::Config,
    fs,
    policy::{AgeBasis, Candidate, Lane, Policy, valid_attribute},
    process::Runner,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub architecture: String,
    pub sources: BTreeMap<String, String>,
    pub packages: Vec<Package>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub policy: Policy,
    #[serde(default)]
    pub sources: Vec<String>,
    pub attribute: Vec<String>,
}
impl Package {
    pub fn allows(&self, source: &str) -> bool {
        if self.sources.is_empty() {
            source == self.policy.source
        } else {
            self.sources.iter().any(|s| s == source)
        }
    }
}
impl Registry {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.packages.len() <= 4096 && self.sources.len() <= 16,
            "package registry too large"
        );
        let mut ids = std::collections::BTreeSet::new();
        for package in &self.packages {
            package.policy.validate()?;
            ensure!(
                ids.insert(&package.policy.package),
                "duplicate package policy"
            );
            ensure!(
                package.allows(&package.policy.source)
                    && package.sources.len() <= 16
                    && package.sources.iter().all(|s| self.sources.contains_key(s)),
                "invalid package source allowlist"
            );
            ensure!(
                package.policy.architecture == self.architecture,
                "registry architecture mismatch"
            );
            ensure!(
                self.sources.contains_key(&package.policy.source),
                "unconfigured package source"
            );
            ensure!(
                valid_attribute(&package.attribute),
                "invalid registry attribute"
            );
        }
        for source in self.sources.values() {
            ensure!(
                source.starts_with("github:")
                    && source.len() <= 512
                    && !source.chars().any(char::is_control),
                "package discovery requires configured GitHub flake sources"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub schema_version: u32,
    pub sequence: u64,
    pub candidates: Vec<Candidate>,
    pub checked_at: BTreeMap<String, u64>,
    pub errors: BTreeMap<String, String>,
}
impl Default for Ledger {
    fn default() -> Self {
        Self {
            schema_version: 1,
            sequence: 0,
            candidates: vec![],
            checked_at: BTreeMap::new(),
            errors: BTreeMap::new(),
        }
    }
}
impl Ledger {
    pub fn load(directory: &Path) -> Result<Self> {
        let ledger: Self = match fs::optional_bounded(
            &directory.join("availability.json"),
            32 * 1024 * 1024,
            "availability ledger too large",
        )? {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Self::default(),
        };
        ensure!(
            ledger.schema_version == 1 && ledger.candidates.len() <= 50000,
            "invalid availability ledger"
        );
        for candidate in &ledger.candidates {
            candidate.validate()?;
        }
        Ok(ledger)
    }
    pub fn save(&self, directory: &Path) -> Result<()> {
        fs::private_directory(directory)?;
        fs::write_json(&directory.join("availability.json"), self, 0o644)
    }
    pub fn observe(&mut self, mut candidate: Candidate, observed_at: u64) -> Result<()> {
        candidate.validate()?;
        ensure!(
            candidate.available_since <= observed_at,
            "publication time is in the future"
        );
        // Version age survives recipe/dependency churn; exact artifacts remain
        // independently selectable so an explicit pin cannot drift.
        if let Some(first) = self
            .candidates
            .iter()
            .filter(|old| old.same_package(&candidate) && old.version == candidate.version)
            .min_by_key(|old| old.available_since)
            .filter(|first| first.available_since < candidate.available_since)
        {
            candidate.available_since = first.available_since;
            candidate.age_basis = first.age_basis;
        }
        let latest_sequence = self
            .candidates
            .iter()
            .filter(|old| old.same_package(&candidate))
            .map(|old| old.sequence)
            .max();
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("availability sequence exhausted")?;
        candidate.sequence = self.sequence;
        let Some(old) = self
            .candidates
            .iter_mut()
            .find(|old| old.same_package(&candidate) && old.release == candidate.release)
        else {
            ensure!(
                self.candidates.len() < 50000,
                "availability retention limit reached"
            );
            self.candidates.push(candidate);
            return Ok(());
        };
        ensure!(
            old.derivation == candidate.derivation,
            "release identity changed derivation"
        );
        // The exact artifact keeps its first locked source and list position.
        candidate.source_path = std::mem::take(&mut old.source_path);
        candidate.source_flake_ref = old.source_flake_ref.take();
        if latest_sequence == Some(old.sequence) {
            candidate.sequence = old.sequence;
        }
        if old.available_since <= candidate.available_since {
            candidate.available_since = old.available_since;
            candidate.age_basis = old.age_basis;
        }
        *old = candidate;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Evaluated {
    package: String,
    version: String,
    derivation: String,
    attribute: Vec<String>,
}
/// One locked provider snapshot and its evaluated package versions.
struct Observed {
    path: String,
    source_ref: String,
    packages: Vec<Evaluated>,
}
impl Ledger {
    fn record(
        &mut self,
        source: &str,
        architecture: &str,
        observed: Observed,
        at: u64,
    ) -> Result<()> {
        for p in observed.packages {
            self.observe(
                Candidate {
                    package: p.package,
                    source: source.into(),
                    architecture: architecture.into(),
                    release: fs::hash(&serde_json::to_vec(&(&p.version, &p.derivation))?),
                    version: p.version,
                    available_since: at,
                    age_basis: AgeBasis::FirstObservation,
                    sequence: 0,
                    source_path: observed.path.clone(),
                    source_flake_ref: Some(observed.source_ref.clone()),
                    attribute: p.attribute,
                    derivation: p.derivation,
                },
                at,
            )?;
        }
        self.checked_at.insert(source.into(), at);
        self.errors.remove(source);
        Ok(())
    }
}

async fn observe_source(registry: &Registry, source: &str, runner: &Runner) -> Result<Observed> {
    let reference = &registry.sources[source];
    let metadata: serde_json::Value = serde_json::from_slice(
        &runner
            .run(
                "nix",
                &[
                    "flake",
                    "metadata",
                    "--json",
                    "--no-write-lock-file",
                    reference,
                ],
            )
            .await?,
    )?;
    let path = metadata["path"]
        .as_str()
        .context("source metadata has no store path")?
        .to_owned();
    ensure!(
        path.starts_with("/nix/store/") && Path::new(&path).is_dir(),
        "invalid resolved package source"
    );
    let nar_hash = metadata["locked"]["narHash"]
        .as_str()
        .context("source metadata has no NAR hash")?
        .to_owned();
    let revision = metadata["locked"]["rev"]
        .as_str()
        .context("source metadata has no revision")?;
    let modified = metadata["locked"]["lastModified"]
        .as_u64()
        .context("source metadata has no modification time")?;
    let source_ref =
        format!("path:{path}?narHash={nar_hash}&rev={revision}&lastModified={modified}");
    let packages: Vec<_> = registry
        .packages
        .iter()
        .filter(|p| {
            (p.policy.source == source || (p.policy.lane == Lane::Component && p.allows(source)))
                && p.policy.lane != Lane::Local
        })
        .collect();
    let temporary = tempfile::tempdir()?;
    let input = temporary.path().join("registry.json");
    fs::write_json(
        &input,
        &serde_json::json!({"source":path,"source_ref":source_ref,"system":registry.architecture,"packages":packages}),
        0o600,
    )?;
    let expression = "{ registryFile }: let r = builtins.fromJSON (builtins.readFile registryFile); pkgs = if builtins.pathExists (r.source + \"/pkgs/top-level/default.nix\") then import r.source { system = r.system; config.allowUnfree = true; } else builtins.getFlake r.source_ref; in map (p: let value = builtins.foldl' (s: k: builtins.getAttr k s) pkgs p.attribute; in { package = p.policy.package; inherit (p) attribute; version = value.version; derivation = value.drvPath; }) r.packages";
    let output = runner
        .run(
            "nix",
            &[
                "eval",
                "--json",
                "--impure",
                "--expr",
                expression,
                "--apply",
                &format!(
                    "f: f {{ registryFile = {}; }}",
                    serde_json::to_string(input.to_str().context("non-UTF8 registry path")?)?
                ),
            ],
        )
        .await?;
    Ok(Observed {
        path,
        source_ref,
        packages: serde_json::from_slice(&output)?,
    })
}

pub async fn discover(config: &Config, runner: &Runner) -> Result<Ledger> {
    config.package_registry.validate()?;
    let mut registry = config.package_registry.clone();
    let (_, policies) = crate::package_plan::policies(config)?;
    for (entry, policy) in registry.packages.iter_mut().zip(policies) {
        entry.policy = policy;
    }
    let directory = config.packages_directory();
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("availability.lock"), true)?
        .context("package discovery is already running")?;
    let roots = directory.join("sources");
    let mut ledger = Ledger::load(&directory)?;
    for source in config.package_registry.sources.keys() {
        match observe_source(&registry, source, runner).await {
            Ok(observed) => {
                let at = crate::job::now();
                fs::private_directory(&roots)?;
                let root = roots.join(fs::hash(observed.path.as_bytes()));
                crate::nix_cli::add_root(runner, &root, Path::new(&observed.path)).await?;
                ledger.record(source, &registry.architecture, observed, at)?;
            }
            Err(error) => {
                let error = format!("{error:#}").chars().take(2000).collect();
                ledger.errors.insert(source.clone(), error);
            }
        }
        ledger.save(&directory)?;
    }
    Ok(ledger)
}

#[cfg(test)]
mod tests {
    use super::Ledger;
    use crate::{
        policy::{Candidate, Policy, Selection, resolve},
        test_packages::{candidate, policy, register},
    };
    #[test]
    fn age_survives_disk_reload_source_churn_and_new_releases() {
        let dir = tempfile::tempdir().unwrap();
        let mut ledger = Ledger::default();
        for day in 11..=13 {
            ledger.observe(candidate("1.0", day), day * 86400).unwrap();
            ledger.save(dir.path()).unwrap();
            ledger = Ledger::load(dir.path()).unwrap();
        }
        let rebuilt = Candidate {
            release: "1.0-recipe-b".into(),
            derivation: "/nix/store/cccccccccccccccccccccccccccccccc-editor.drv".into(),
            ..candidate("1.0", 13)
        };
        ledger.observe(rebuilt, 13 * 86400).unwrap();
        let pinned = Policy {
            pin: Some("1.0".into()),
            ..policy()
        };
        assert!(
            matches!(resolve(&pinned, &ledger.candidates, 14 * 86400).unwrap(), Selection::Selected { candidate, .. } if candidate.derivation.contains("bbbbbbbb"))
        );
        assert_eq!(ledger.candidates[1].available_since, 11 * 86400);
        ledger.observe(candidate("2.0", 13), 13 * 86400).unwrap();
        ledger.save(dir.path()).unwrap();
        ledger = Ledger::load(dir.path()).unwrap();
        assert_eq!(ledger.candidates[0].available_since, 11 * 86400);
        assert!(
            matches!(resolve(&policy(), &ledger.candidates, 14 * 86400).unwrap(), Selection::Selected { candidate, .. } if candidate.version == "1.0")
        );
        // A release cannot change its artifact, nor be published in the future.
        let changed = Candidate {
            derivation: "/nix/store/dddddddddddddddddddddddddddddddd-editor.drv".into(),
            ..candidate("1.0", 14)
        };
        assert!(ledger.observe(changed, 14 * 86400).is_err());
        assert!(ledger.observe(candidate("3.0", 20), 19 * 86400).is_err());
        let mut config = crate::test_config::config(dir.path());
        register(&mut config, &["stable"]);
        config.package_registry.validate().unwrap();
        config
            .package_registry
            .sources
            .insert("local".into(), "path:/srv".into());
        assert!(config.package_registry.validate().is_err());
    }
}
