//! One configured `editor` package and its offline availability evidence.
use crate::{
    availability::{Ledger, Package},
    config::Config,
    policy::{AgeBasis, Candidate, Lane, Policy},
};

pub fn policy() -> Policy {
    Policy {
        package: "editor".into(),
        source: "stable".into(),
        architecture: "x86_64-linux".into(),
        lane: Lane::Stable,
        wait_seconds: 3 * 86400,
        pin: None,
    }
}

/// Release `version`, published at the start of `day`.
pub fn candidate(version: &str, day: u64) -> Candidate {
    Candidate {
        package: "editor".into(),
        source: "stable".into(),
        architecture: "x86_64-linux".into(),
        version: version.into(),
        release: version.into(),
        available_since: day * 86400,
        age_basis: AgeBasis::PackagePublication,
        sequence: day,
        source_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source".into(),
        source_flake_ref: None,
        attribute: vec!["editor".into()],
        derivation: format!("/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-editor-{version}.drv"),
    }
}

/// Configure `editor` with `sources`; the first is its default source.
pub fn register(config: &mut Config, sources: &[&str]) {
    let registry = &mut config.package_registry;
    registry.architecture = "x86_64-linux".into();
    for source in sources {
        registry
            .sources
            .insert((*source).into(), format!("github:NixOS/nixpkgs/{source}"));
    }
    registry.packages.push(Package {
        policy: policy(),
        sources: sources.iter().map(|s| (*s).into()).collect(),
        attribute: vec!["editor".into()],
    });
}

/// Persist `candidates` as observed at their publication times.
pub fn record(config: &Config, candidates: &[Candidate]) -> Ledger {
    let mut ledger = Ledger::default();
    for candidate in candidates {
        ledger
            .observe(candidate.clone(), candidate.available_since)
            .unwrap();
    }
    ledger.save(&config.packages_directory()).unwrap();
    ledger
}
