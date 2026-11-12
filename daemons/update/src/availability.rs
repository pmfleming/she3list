//! Durable source observations; deployment approval never owns these clocks.
use crate::{
    config::Config,
    fs,
    policy::{AgeBasis, Candidate, Lane, Policy},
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
    pub attribute: Vec<String>,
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
                package.policy.architecture == self.architecture,
                "registry architecture mismatch"
            );
            ensure!(
                self.sources.contains_key(&package.policy.source),
                "unconfigured package source"
            );
            ensure!(
                !package.attribute.is_empty()
                    && package.attribute.len() <= 8
                    && package
                        .attribute
                        .iter()
                        .all(|x| crate::policy::identifier(x) && !x.contains('/')),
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
        let path = directory.join("availability.json");
        let ledger: Self = if fs::optional_metadata(&path)?.is_some() {
            serde_json::from_slice(&fs::read_bounded(
                &path,
                32 * 1024 * 1024,
                "availability ledger too large",
            )?)?
        } else {
            Self::default()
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
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("availability sequence exhausted")?;
        candidate.sequence = self.sequence;
        if let Some(old) = self.candidates.iter_mut().find(|old| {
            old.package == candidate.package
                && old.source == candidate.source
                && old.architecture == candidate.architecture
                && old.release == candidate.release
        }) {
            if old.derivation == candidate.derivation {
                candidate.source_path = old.source_path.clone();
                candidate.sequence = old.sequence;
            }
            // A source/recipe update may change the exact derivation without
            // changing how long this release has been available.
            if old.available_since <= candidate.available_since {
                candidate.available_since = old.available_since;
                candidate.age_basis = old.age_basis.clone();
            }
            *old = candidate;
        } else {
            ensure!(
                self.candidates.len() < 50000,
                "availability retention limit reached"
            );
            self.candidates.push(candidate);
        }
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

async fn observe_source(
    registry: &Registry,
    source: &str,
    runner: &Runner,
) -> Result<(String, Vec<Evaluated>)> {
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
    let packages: Vec<_> = registry
        .packages
        .iter()
        .filter(|p| {
            (p.policy.source == source || p.policy.lane == Lane::Component)
                && p.policy.lane != Lane::Local
        })
        .collect();
    let temporary = tempfile::tempdir()?;
    let input = temporary.path().join("registry.json");
    fs::write_json(
        &input,
        &serde_json::json!({"source":path,"system":registry.architecture,"packages":packages}),
        0o600,
    )?;
    let expression = "{ registryFile }: let r = builtins.fromJSON (builtins.readFile registryFile); pkgs = import r.source { system = r.system; config.allowUnfree = true; }; in map (p: let value = builtins.foldl' (s: k: builtins.getAttr k s) pkgs p.attribute; in { package = p.policy.package; inherit (p) attribute; version = value.version; derivation = value.drvPath; }) r.packages";
    let output = runner
        .run(
            "nix",
            &[
                "eval",
                "--json",
                "--impure",
                "--expr",
                expression,
                "--argstr",
                "registryFile",
                input.to_str().context("non-UTF8 registry path")?,
            ],
        )
        .await?;
    Ok((path, serde_json::from_slice(&output)?))
}

pub async fn discover(config: &Config, runner: &Runner) -> Result<Ledger> {
    config.package_registry.validate()?;
    let mut registry = config.package_registry.clone();
    let (_, policies) = crate::package_plan::policies(config)?;
    for entry in &mut registry.packages {
        if let Some(policy) = policies.iter().find(|p| p.package == entry.policy.package) {
            entry.policy = policy.clone();
        }
    }
    let directory = config.state_directory.join("packages");
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("availability.lock"), true)?
        .context("package discovery is already running")?;
    let mut ledger = Ledger::load(&directory)?;
    for source in config.package_registry.sources.keys() {
        match observe_source(&registry, source, runner).await {
            Ok((path, packages)) => {
                let at = crate::job::now();
                let roots = directory.join("sources");
                fs::private_directory(&roots)?;
                let root = roots.join(fs::hash(path.as_bytes()));
                runner
                    .run(
                        "nix-store",
                        &[
                            "--add-root".as_ref(),
                            root.as_os_str(),
                            "--indirect".as_ref(),
                            "--realise".as_ref(),
                            Path::new(&path).as_os_str(),
                        ],
                    )
                    .await?;
                for p in packages {
                    ledger.observe(
                        Candidate {
                            package: p.package,
                            source: source.clone(),
                            architecture: config.package_registry.architecture.clone(),
                            release: fs::hash(p.version.as_bytes()),
                            version: p.version,
                            available_since: at,
                            age_basis: AgeBasis::FirstObservation,
                            sequence: 0,
                            source_path: path.clone(),
                            attribute: p.attribute,
                            derivation: p.derivation,
                        },
                        at,
                    )?;
                }
                ledger.checked_at.insert(source.clone(), at);
                ledger.errors.remove(source);
            }
            Err(error) => {
                ledger.errors.insert(
                    source.clone(),
                    format!("{error:#}").chars().take(2000).collect(),
                );
            }
        }
        ledger.save(&directory)?;
    }
    Ok(ledger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Selection, resolve};
    #[test]
    fn age_survives_disk_reload_source_churn_and_new_releases() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy {
            package: "editor".into(),
            source: "stable".into(),
            architecture: "x86_64-linux".into(),
            lane: Lane::Stable,
            wait_seconds: 3 * 86400,
            pin: None,
        };
        let candidate = |version: &str, day| Candidate {
            package: policy.package.clone(),
            source: policy.source.clone(),
            architecture: policy.architecture.clone(),
            version: version.into(),
            release: version.into(),
            available_since: day * 86400,
            age_basis: AgeBasis::FirstObservation,
            sequence: 0,
            source_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source".into(),
            attribute: vec!["editor".into()],
            derivation: "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-editor.drv".into(),
        };
        let mut ledger = Ledger::default();
        for day in 11..=13 {
            ledger.observe(candidate("1.0", day), day * 86400).unwrap();
            ledger.save(dir.path()).unwrap();
            ledger = Ledger::load(dir.path()).unwrap();
        }
        ledger.observe(candidate("2.0", 13), 13 * 86400).unwrap();
        ledger.save(dir.path()).unwrap();
        ledger = Ledger::load(dir.path()).unwrap();
        assert_eq!(ledger.candidates[0].available_since, 11 * 86400);
        assert!(
            matches!(resolve(&policy, &ledger.candidates, 14 * 86400).unwrap(), Selection::Selected { candidate: Candidate { version, .. }, .. } if version == "1.0")
        );
    }
}
