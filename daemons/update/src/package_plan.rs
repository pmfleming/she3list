//! One policy projection for manual rebuilds and the scheduled system worker.
use crate::{
    availability::Ledger,
    config::Config,
    fs,
    policy::{Candidate, Policy, Selection, resolve},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub const SNAPSHOT_FILE: &str = ".update-packages.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policies {
    pub revision: u64,
    pub overrides: BTreeMap<String, Policy>,
}

pub fn policies(config: &Config) -> Result<(String, Vec<Policy>)> {
    let saved: Policies =
        fs::read_json(&config.state_directory.join("packages/policy.json"))?.unwrap_or_default();
    let policies = effective_policies(config, &saved)?;
    Ok((
        fs::hash(&serde_json::to_vec(&(&saved, &policies))?),
        policies,
    ))
}

pub fn effective_policies(config: &Config, saved: &Policies) -> Result<Vec<Policy>> {
    let mut policies = Vec::new();
    for entry in &config.package_registry.packages {
        let p = saved
            .overrides
            .get(&entry.policy.package)
            .unwrap_or(&entry.policy)
            .clone();
        validate_policy(config, &entry.policy, &p)?;
        policies.push(p);
    }
    ensure!(
        saved
            .overrides
            .keys()
            .all(|key| policies.iter().any(|p| &p.package == key)),
        "policy contains an unconfigured package"
    );
    Ok(policies)
}

pub fn validate_policy(config: &Config, original: &Policy, p: &Policy) -> Result<()> {
    p.validate()?;
    ensure!(
        p.package == original.package
            && p.architecture == original.architecture
            && p.lane == original.lane,
        "package policy identity/lane cannot change"
    );
    ensure!(
        config.package_registry.sources.contains_key(&p.source)
            && config
                .package_registry
                .packages
                .iter()
                .find(|entry| entry.policy.package == original.package)
                .is_some_and(|entry| entry.allows(&p.source)),
        "source is not configured"
    );
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: u32,
    pub policy_hash: String,
    pub selections: Vec<Candidate>,
}

pub fn make(config: &Config, at: u64) -> Result<Plan> {
    let ledger = Ledger::load(&config.state_directory.join("packages"))?;
    let (policy_hash, policies) = policies(config)?;
    let mut selections = Vec::new();
    for policy in policies {
        let mut policy = policy;
        // An independent AI pin applies to that profile. The immutable fallback
        // still comes from its Nix provider and is labelled separately in reads.
        if policy.lane == crate::policy::Lane::Ai {
            policy.pin = None;
        }
        match resolve(&policy, &ledger.candidates, at)? {
            Selection::Selected { candidate, .. } => selections.push(candidate),
            Selection::PinUnavailable => bail!("pinned release unavailable for {}", policy.package),
            Selection::Waiting { .. } | Selection::Unavailable | Selection::LocalSnapshot => {}
        }
    }
    Ok(Plan {
        schema_version: 1,
        policy_hash,
        selections,
    })
}

pub fn verify(config: &Config, plan: &Plan, at: u64) -> Result<()> {
    ensure!(
        plan.schema_version == 1 && plan.selections.len() <= 4096,
        "invalid package plan"
    );
    let (hash, mut policies) = policies(config)?;
    for policy in &mut policies {
        if policy.lane == crate::policy::Lane::Ai {
            policy.pin = None;
        }
    }
    ensure!(
        hash == plan.policy_hash,
        "package policy changed during build"
    );
    let ledger = Ledger::load(&config.state_directory.join("packages"))?;
    let mut identities = std::collections::BTreeSet::new();
    for candidate in &plan.selections {
        ensure!(
            identities.insert(&candidate.package),
            "duplicate package selection"
        );
        let policy = policies
            .iter()
            .find(|p| p.package == candidate.package)
            .context("unconfigured selected package")?;
        ensure!(
            ledger.candidates.iter().any(|c| c == candidate),
            "selected package evidence changed during build"
        );
        ensure!(
            matches!(
                resolve(policy, std::slice::from_ref(candidate), at)?,
                Selection::Selected { .. }
            ),
            "selected package is no longer allowed"
        );
    }
    // Omission must not bypass a pin or an already eligible selection.
    for policy in &policies {
        if !identities.contains(&policy.package) {
            ensure!(
                !matches!(
                    resolve(policy, &ledger.candidates, at)?,
                    Selection::Selected { .. } | Selection::PinUnavailable
                ),
                "package became eligible during build; resolve again"
            );
        }
    }
    Ok(())
}

pub fn inject(root: &Path, plan: &Plan) -> Result<()> {
    fs::write_json(&root.join(SNAPSHOT_FILE), plan, 0o644)
}

pub fn same_installed(config: &Config, plan: &Plan) -> bool {
    let path = config
        .active_system
        .join("etc/shelllist/package-selections.json");
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| fs::read_json::<Plan>(&p).ok().flatten())
        .is_some_and(|old| {
            old.policy_hash == plan.policy_hash
                && old.selections.len() == plan.selections.len()
                && old
                    .selections
                    .iter()
                    .zip(&plan.selections)
                    .all(|(a, b)| a.package == b.package && a.derivation == b.derivation)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_cannot_omit_an_eligible_package_or_survive_a_new_pin() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::test_config::config(dir.path());
        let policy = Policy {
            package: "editor".into(),
            source: "stable".into(),
            architecture: "x86_64-linux".into(),
            lane: crate::policy::Lane::Stable,
            wait_seconds: 3 * 86400,
            pin: None,
        };
        config.package_registry.architecture = policy.architecture.clone();
        config
            .package_registry
            .sources
            .insert("stable".into(), "github:NixOS/nixpkgs/nixos-26.05".into());
        config
            .package_registry
            .packages
            .push(crate::availability::Package {
                sources: vec!["stable".into()],
                policy,
                attribute: vec!["editor".into()],
            });
        let mut ledger = Ledger::default();
        ledger
            .observe(
                Candidate {
                    package: "editor".into(),
                    source: "stable".into(),
                    architecture: "x86_64-linux".into(),
                    version: "1.0".into(),
                    release: "release-a".into(),
                    available_since: 11 * 86400,
                    age_basis: crate::policy::AgeBasis::PackagePublication,
                    sequence: 0,
                    source_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source".into(),
                    source_flake_ref: None,
                    attribute: vec!["editor".into()],
                    derivation: "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-editor.drv".into(),
                },
                11 * 86400,
            )
            .unwrap();
        ledger
            .save(&config.state_directory.join("packages"))
            .unwrap();
        let mut plan = make(&config, 14 * 86400).unwrap();
        verify(&config, &plan, 14 * 86400).unwrap();
        let selected = plan.selections.pop().unwrap();
        assert!(verify(&config, &plan, 14 * 86400).is_err());
        plan.selections.push(selected);
        let mut override_policy = config.package_registry.packages[0].policy.clone();
        override_policy.pin = Some("another-release".into());
        fs::write_json(
            &config.state_directory.join("packages/policy.json"),
            &Policies {
                revision: 1,
                overrides: [("editor".into(), override_policy)].into(),
            },
            0o644,
        )
        .unwrap();
        assert!(verify(&config, &plan, 14 * 86400).is_err());
    }
}
