//! Bounded settings socket. Only the configured source user may change policy.
use crate::{
    config::Config,
    fs,
    package_plan::{Policies, effective_policies, validate_policy},
    vendor::Tool,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub package: String,
    pub source: String,
    pub pin: Option<String>,
    pub expected_revision: u64,
}
pub fn tool(package: &str) -> Option<Tool> {
    match package {
        "claude-code" => Some(Tool::Claude),
        "codex" => Some(Tool::Codex),
        "antigravity-cli" => Some(Tool::Antigravity),
        "pi-coding-agent" => Some(Tool::Pi),
        "t3code" => Some(Tool::T3),
        _ => None,
    }
}

pub fn view(config: &Config, package: &str, store_path: Option<&str>) -> Result<Value> {
    let mut id = package.to_owned();
    if let Some(path) = store_path {
        let inventory_path = std::fs::canonicalize(
            config
                .active_system
                .join("etc/shelllist/application-inventory.json"),
        )?;
        let inventory: Value = serde_json::from_slice(&fs::read_bounded(
            &inventory_path,
            4 * 1024 * 1024,
            "inventory too large",
        )?)?;
        let item = inventory["packages"]
            .as_array()
            .context("inventory missing packages")?
            .iter()
            .find(|p| p["store_path"] == path)
            .context("installation is no longer declared")?;
        id = item["package_id"]
            .as_str()
            .or_else(|| item["name"].as_str())
            .context("package identity missing")?
            .into();
    }
    let state: Policies =
        fs::read_json(&config.state_directory.join("packages/policy.json"))?.unwrap_or_default();
    let all = effective_policies(config, &state)?;
    let Some(policy) = all.into_iter().find(|p| p.package == id) else {
        return Ok(json!({"available":false}));
    };
    let ledger = crate::availability::Ledger::load(&config.state_directory.join("packages"))?;
    let mut seen_versions = std::collections::BTreeSet::new();
    let mut candidates: Vec<_> = ledger
        .candidates
        .iter()
        .filter(|c| c.package == id && c.source == policy.source)
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.sequence));
    let versions: Vec<_> = candidates
        .into_iter()
        .filter(|c| {
            seen_versions.insert(c.version.clone()) || policy.pin.as_ref() == Some(&c.release)
        })
        .take(100)
        .map(|c| json!({"value":c.release,"label":c.version}))
        .collect();
    let vendor = tool(&id).and_then(|tool| {
        crate::vendor::reports(config)
            .into_iter()
            .find(|r| r.tool == tool)
    });
    Ok(
        json!({"available":true,"revision":state.revision,"policy":policy,"sources":config.package_registry.sources.keys().filter(|source| config.package_registry.packages.iter().any(|p| p.policy.package == id && p.allows(source))).collect::<Vec<_>>(),"versions":versions,"vendor":vendor}),
    )
}

pub fn update(config: &Config, request: Request) -> Result<Value> {
    let _deployment = fs::lock(&config.deployment_lock, false)?
        .context("deployment in progress; retry after it completes")?;
    let directory = config.state_directory.join("packages");
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("policy.lock"), true)?
        .context("another policy change is in progress")?;
    let path = directory.join("policy.json");
    let mut saved: Policies = fs::read_json(&path)?.unwrap_or_default();
    ensure!(
        saved.revision == request.expected_revision,
        "stale policy revision; refresh before saving"
    );
    let original = &config
        .package_registry
        .packages
        .iter()
        .find(|p| p.policy.package == request.package)
        .context("unconfigured package")?
        .policy;
    let mut policy = saved
        .overrides
        .get(&request.package)
        .unwrap_or(original)
        .clone();
    policy.source = request.source;
    policy.pin = request.pin;
    let runner = crate::process::Runner::new(config.runtime_path.as_str());
    let profiles = crate::vendor::profiles::Profiles {
        config,
        runner: &runner,
    };
    let vendor_tool = tool(&policy.package);
    let _vendor_lock = if let Some(tool) = vendor_tool {
        profiles.initialize(tool)?;
        Some(
            fs::lock(&profiles.directory(tool).join("update.lock"), true)?
                .context("AI update in progress; retry after it completes")?,
        )
    } else {
        None
    };
    if let Some(tool) = vendor_tool {
        ensure!(
            policy.source == original.source,
            "AI source is owned by its configured provider"
        );
        if policy.pin.as_deref() == Some("installed") {
            let release = profiles
                .installed(tool)?
                .context("no independently installed version to pin")?;
            policy.pin = Some(fs::hash(release.version.as_bytes()));
        }
        if let Some(pin) = &policy.pin {
            let installed = profiles
                .installed(tool)?
                .context("no installed vendor release")?;
            ensure!(
                *pin == fs::hash(installed.version.as_bytes()),
                "AI pins currently select the installed provider version"
            );
        }
    } else if let Some(pin) = &policy.pin {
        let ledger = crate::availability::Ledger::load(&directory)?;
        ensure!(
            ledger
                .candidates
                .iter()
                .any(|c| c.matches(&policy) && &c.release == pin),
            "pin has no recorded package source"
        );
    }
    validate_policy(config, original, &policy)?;
    saved.revision = saved
        .revision
        .checked_add(1)
        .context("policy revision exhausted")?;
    saved
        .overrides
        .insert(policy.package.clone(), policy.clone());
    fs::write_json(&path, &saved, 0o644)?;
    if let Some(tool) = vendor_tool
        && policy.pin.is_none()
    {
        fs::remove(&profiles.directory(tool).join("hold.json"))?;
    }
    view(config, &policy.package, None)
}

pub fn serve(config: &Config) -> Result<()> {
    let peer = nix::sys::socket::getsockopt(
        &std::io::stdin(),
        nix::sys::socket::sockopt::PeerCredentials,
    )?;
    let user =
        nix::unistd::User::from_name(&config.username)?.context("configured user missing")?;
    ensure!(
        peer.uid() == user.uid.as_raw() || peer.uid() == 0,
        "policy caller is not the configured user"
    );
    let mut line = String::new();
    std::io::stdin().lock().take(16385).read_line(&mut line)?;
    ensure!(
        line.len() <= 16384 && line.ends_with('\n'),
        "invalid policy request framing"
    );
    let result = serde_json::from_str(&line)
        .map_err(anyhow::Error::from)
        .and_then(|request| update(config, request));
    let reply = match result {
        Ok(value) => json!({"ok":true,"policy":value}),
        Err(e) => json!({"ok":false,"error":e.to_string()}),
    };
    writeln!(std::io::stdout(), "{reply}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        availability::{Ledger, Package},
        policy::{AgeBasis, Candidate, Lane, Policy},
    };
    #[test]
    fn pin_unpin_and_source_changes_preserve_age_and_reject_stale_saves() {
        let root = tempfile::tempdir().unwrap();
        let mut config = crate::test_config::config(root.path());
        drop(fs::lock(&config.deployment_lock, true).unwrap());
        let policy = Policy {
            package: "editor".into(),
            source: "stable".into(),
            architecture: "x86_64-linux".into(),
            lane: Lane::Stable,
            wait_seconds: 259200,
            pin: None,
        };
        config.package_registry.architecture = policy.architecture.clone();
        config.package_registry.sources = [
            ("stable".into(), "github:NixOS/nixpkgs/nixos-26.05".into()),
            (
                "unstable".into(),
                "github:NixOS/nixpkgs/nixos-unstable".into(),
            ),
        ]
        .into();
        config.package_registry.packages.push(Package {
            sources: vec!["stable".into(), "unstable".into()],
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
                    age_basis: AgeBasis::PackagePublication,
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
        let before =
            std::fs::read(config.state_directory.join("packages/availability.json")).unwrap();
        let mut request = Request {
            package: "editor".into(),
            source: "stable".into(),
            pin: Some("release-a".into()),
            expected_revision: 0,
        };
        let pinned = update(&config, request.clone()).unwrap();
        assert_eq!(pinned["revision"], 1);
        assert_eq!(pinned["policy"]["pin"], "release-a");
        assert!(
            update(&config, request.clone())
                .unwrap_err()
                .to_string()
                .contains("stale")
        );
        request.expected_revision = 1;
        request.pin = Some("unrecorded".into());
        assert!(update(&config, request.clone()).is_err());
        request.pin = None;
        request.source = "untrusted".into();
        assert!(update(&config, request.clone()).is_err());
        request.source = "unstable".into();
        let changed = update(&config, request).unwrap();
        assert_eq!(changed["revision"], 2);
        assert_eq!(changed["policy"]["source"], "unstable");
        assert!(changed["policy"]["pin"].is_null());
        assert_eq!(
            before,
            std::fs::read(config.state_directory.join("packages/availability.json")).unwrap()
        );
    }
}
