//! Bounded settings socket. Only the configured source user may change policy.
use crate::{
    availability::Ledger,
    config::Config,
    fs,
    package_plan::{Policies, effective_policies, validate_policy},
    policy::Policy,
    vendor::{Tool, profiles::Profiles},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    path::Path,
};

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

/// The package declared by an installed store path in the active system.
fn installed_package(config: &Config, store_path: &str) -> Result<String> {
    let inventory = crate::generations::document(
        &config.active_system,
        "etc/shelllist/application-inventory.json",
    )?;
    let item = inventory["packages"]
        .as_array()
        .context("inventory missing packages")?
        .iter()
        .find(|p| p["store_path"] == store_path)
        .context("installation is no longer declared")?;
    Ok(item["package_id"]
        .as_str()
        .or_else(|| item["name"].as_str())
        .context("package identity missing")?
        .into())
}

/// Newest first, one entry per version, keeping a pinned release visible.
fn versions(ledger: &Ledger, policy: &Policy) -> Vec<Value> {
    let mut candidates: Vec<_> = ledger
        .candidates
        .iter()
        .filter(|c| c.package == policy.package && c.source == policy.source)
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.sequence));
    let mut seen = std::collections::BTreeSet::new();
    candidates
        .into_iter()
        .filter(|c| seen.insert(&c.version) || policy.pin.as_ref() == Some(&c.release))
        .take(100)
        .map(|c| json!({"value":c.release,"label":c.version}))
        .collect()
}

pub fn view(config: &Config, package: &str, store_path: Option<&str>) -> Result<Value> {
    let id = match store_path {
        Some(path) => installed_package(config, path)?,
        None => package.to_owned(),
    };
    let state = Policies::load(config)?;
    let Some(policy) = effective_policies(config, &state)?
        .into_iter()
        .find(|p| p.package == id)
    else {
        return Ok(json!({"available":false}));
    };
    let ledger = Ledger::load(&config.packages_directory())?;
    let vendor = tool(&id).and_then(|tool| {
        crate::vendor::reports(config)
            .into_iter()
            .find(|r| r.tool == tool)
    });
    let entry = config
        .package_registry
        .packages
        .iter()
        .find(|p| p.policy.package == id);
    let sources: Vec<_> = config
        .package_registry
        .sources
        .keys()
        .filter(|source| entry.is_some_and(|entry| entry.allows(source)))
        .collect();
    Ok(
        json!({"available":true,"revision":state.revision,"versions":versions(&ledger, &policy),
        "policy":policy,"sources":sources,"vendor":vendor}),
    )
}

/// Hold the tool's update lock; AI pins select only the installed release.
fn pin_vendor(
    profiles: &Profiles,
    tool: Tool,
    original: &Policy,
    policy: &mut Policy,
) -> Result<nix::fcntl::Flock<std::fs::File>> {
    profiles.initialize(tool)?;
    let lock = fs::lock(&profiles.directory(tool).join("update.lock"), true)?
        .context("AI update in progress; retry after it completes")?;
    ensure!(
        policy.source == original.source,
        "AI source is owned by its configured provider"
    );
    if let Some(pin) = policy.pin.as_mut() {
        let requested = *pin == "installed";
        let installed = profiles.installed(tool)?.context(if requested {
            "no independently installed version to pin"
        } else {
            "no installed vendor release"
        })?;
        let installed = fs::hash(installed.version.as_bytes());
        if requested {
            pin.clone_from(&installed);
        }
        ensure!(
            *pin == installed,
            "AI pins currently select the installed provider version"
        );
    }
    Ok(lock)
}

fn pin_recorded(directory: &Path, policy: &Policy) -> Result<()> {
    if let Some(pin) = &policy.pin {
        let ledger = Ledger::load(directory)?;
        ensure!(
            ledger
                .candidates
                .iter()
                .any(|c| c.matches(policy) && &c.release == pin),
            "pin has no recorded package source"
        );
    }
    Ok(())
}

pub fn update(config: &Config, request: Request) -> Result<Value> {
    let _deployment = fs::lock(&config.deployment_lock, false)?
        .context("deployment in progress; retry after it completes")?;
    let directory = config.packages_directory();
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("policy.lock"), true)?
        .context("another policy change is in progress")?;
    let mut saved = Policies::load(config)?;
    ensure!(
        saved.revision == request.expected_revision,
        "stale policy revision; refresh before saving"
    );
    let entry = config
        .package_registry
        .packages
        .iter()
        .find(|p| p.policy.package == request.package)
        .context("unconfigured package")?;
    let mut policy = saved
        .overrides
        .get(&request.package)
        .unwrap_or(&entry.policy)
        .clone();
    policy.source = request.source;
    policy.pin = request.pin;
    let runner = config.runner();
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    let vendor_tool = tool(&policy.package);
    let _vendor_lock = match vendor_tool {
        Some(tool) => Some(pin_vendor(&profiles, tool, &entry.policy, &mut policy)?),
        None => {
            pin_recorded(&directory, &policy)?;
            None
        }
    };
    validate_policy(config, entry, &policy)?;
    saved.revision = saved
        .revision
        .checked_add(1)
        .context("policy revision exhausted")?;
    saved
        .overrides
        .insert(policy.package.clone(), policy.clone());
    fs::write_json(&Policies::path(config), &saved, 0o644)?;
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
    let user = config.user()?;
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
    use super::{Request, update, view};
    use crate::{
        fs,
        test_packages::{candidate, record, register},
    };
    use serde_json::json;
    #[test]
    fn pin_unpin_and_source_changes_preserve_age_and_reject_stale_saves() {
        let root = tempfile::tempdir().unwrap();
        let mut config = crate::test_config::config(root.path());
        drop(fs::lock(&config.deployment_lock, true).unwrap());
        register(&mut config, &["stable", "unstable"]);
        record(&config, &[candidate("1.0", 11)]);
        let ledger = config.packages_directory().join("availability.json");
        let before = std::fs::read(&ledger).unwrap();
        assert_eq!(
            view(&config, "unconfigured", None).unwrap()["available"],
            false
        );
        let mut request = Request {
            package: "editor".into(),
            source: "stable".into(),
            pin: Some("1.0".into()),
            expected_revision: 0,
        };
        let pinned = update(&config, request.clone()).unwrap();
        assert_eq!(pinned["revision"], 1);
        assert_eq!(pinned["policy"]["pin"], "1.0");
        assert_eq!(pinned["versions"], json!([{"value":"1.0","label":"1.0"}]));
        assert_eq!(pinned["sources"], json!(["stable", "unstable"]));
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
        assert_eq!(before, std::fs::read(&ledger).unwrap());
    }
}
