//! The background check is observation only: it records when the system was
//! last checked and publishes the pending set. It never builds, stages or
//! activates anything; only the owner's Update request does.
use crate::{
    config::Config,
    fs,
    job::{Phase, Status},
    package_plan::Plan,
    policy::{Lane, Selection, resolve},
    upstream,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use shelllist_update_status::pending::{
    FILE_NAME, PendingItem, PendingSet, SCHEMA_VERSION, WaitingItem, identity,
};
use std::path::Path;

const DAY: u64 = 86400;
const RECORD: &str = "check.json";

/// When the last completed check ran, and in which boot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckRecord {
    pub at: u64,
    pub boot_id: String,
}

pub fn boot_id() -> Result<String> {
    Ok(std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .to_owned())
}

pub fn last_check(config: &Config) -> Result<Option<CheckRecord>> {
    fs::read_json(&config.state_directory.join(RECORD))
}

/// Once after each boot, then at most once per `check_seconds` of wall time,
/// so a suspended day still counts as a day.
pub fn due(config: &Config, now: u64, boot: &str) -> Result<bool> {
    Ok(last_check(config)?.is_none_or(|record| {
        record.boot_id != boot || !crate::job::recent(record.at, now, config.check_seconds)
    }))
}

pub fn record_check(config: &Config, now: u64) -> Result<()> {
    fs::write_json(
        &config.state_directory.join(RECORD),
        &CheckRecord {
            at: now,
            boot_id: boot_id()?,
        },
        0o644,
    )?;
    // Older readers (status --json) know the check by this file.
    let delayed = config.state_directory.join("delayed");
    fs::private_directory(&delayed)?;
    fs::atomic_write(
        &delayed.join("last-check"),
        format!("{now}\n").as_bytes(),
        0o644,
    )
}

pub fn load(config: &Config) -> Result<Option<PendingSet>> {
    fs::optional_bounded(
        &config.state_directory.join(FILE_NAME),
        shelllist_update_status::pending::MAX_BYTES as u64,
        "pending update set too large",
    )?
    .map(|bytes| Ok(PendingSet::decode(&bytes)?))
    .transpose()
}

pub fn publish(config: &Config, set: &PendingSet) -> Result<()> {
    fs::atomic_write(
        &config.state_directory.join(FILE_NAME),
        &set.encode()?,
        0o644,
    )
}

fn short(revision: &str) -> String {
    revision.chars().take(7).collect()
}
fn first_line(error: &str) -> String {
    error
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// The selections recorded inside the running system.
pub fn installed_plan(system: &Path) -> Option<Plan> {
    let path = std::fs::canonicalize(system.join("etc/shelllist/package-selections.json")).ok()?;
    fs::read_json::<Plan>(&path).ok().flatten()
}

fn inputs(config: &Config, now: u64, set: &mut PendingSet) {
    let inputs = match upstream::report(config, now) {
        Ok(inputs) => inputs,
        Err(error) => {
            set.errors.push(format!(
                "Base inputs: {}",
                first_line(&format!("{error:#}"))
            ));
            return;
        }
    };
    for input in inputs {
        let key = format!("input:{}", input.name);
        let from = input.installed.as_ref().map(|p| short(&p.revision));
        let from_at = input.installed.as_ref().map(|p| p.at);
        if let Some(error) = &input.error {
            set.errors
                .push(format!("{}: {}", input.title, first_line(error)));
        }
        if let Some(eligible) = &input.eligible {
            set.items.push(PendingItem {
                key,
                kind: "input".into(),
                name: input.title.clone(),
                from,
                to: Some(short(&eligible.revision)),
                target: Some(eligible.revision.clone()),
                from_at,
                to_at: Some(eligible.at),
                channel: input.channel.into(),
                behind_days: input.behind_days,
                since: None,
            });
        } else if let (Some(eligible_at), Some(latest)) = (input.eligible_at, &input.latest) {
            set.waiting.push(WaitingItem {
                key,
                name: input.title.clone(),
                from,
                to: Some(short(&latest.revision)),
                eligible_at,
            });
        }
    }
}

fn packages(config: &Config, now: u64, set: &mut PendingSet) {
    let result = (|| -> Result<()> {
        let ledger = crate::availability::Ledger::load(&config.packages_directory())?;
        for (source, error) in &ledger.errors {
            set.errors
                .push(format!("Package source {source}: {}", first_line(error)));
        }
        let plan = crate::package_plan::make(config, now)?;
        let installed = installed_plan(&config.active_system);
        let (_, policies) = crate::package_plan::policies(config)?;
        for policy in policies.iter().filter(|p| p.lane != Lane::Local) {
            let key = format!("package:{}", policy.package);
            let old = installed
                .iter()
                .flat_map(|p| &p.selections)
                .find(|c| c.package == policy.package);
            let from = old.map(|c| c.version.clone());
            match plan.selections.iter().find(|c| c.package == policy.package) {
                Some(new) if old.is_none_or(|old| old.derivation != new.derivation) => {
                    let behind = crate::generations::behind(
                        policy,
                        &ledger.candidates,
                        from.as_deref(),
                        now,
                    );
                    set.items.push(PendingItem {
                        key,
                        kind: "package".into(),
                        name: policy.package.clone(),
                        from,
                        to: Some(new.version.clone()),
                        target: Some(new.derivation.clone()),
                        from_at: None,
                        to_at: None,
                        channel: policy.source.clone(),
                        behind_days: Some(behind["days"].as_u64().unwrap_or(0)),
                        since: behind["since"].as_u64(),
                    });
                }
                Some(_) => {}
                None => {
                    if let Selection::Waiting { eligible_at } =
                        resolve(policy, &ledger.candidates, now)?
                    {
                        let latest = ledger
                            .candidates
                            .iter()
                            .filter(|c| c.matches(policy))
                            .max_by_key(|c| c.sequence);
                        set.waiting.push(WaitingItem {
                            key,
                            name: policy.package.clone(),
                            from,
                            to: latest.map(|c| c.version.clone()),
                            eligible_at,
                        });
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        set.errors
            .push(format!("Packages: {}", first_line(&format!("{error:#}"))));
    }
}

fn tools(config: &Config, now: u64, previous: Option<&PendingSet>, set: &mut PendingSet) {
    for tool in crate::vendor::reports(config) {
        if let Some(error) = &tool.error {
            set.errors
                .push(format!("{}: {}", tool.tool, first_line(error)));
        }
        if tool.hold.is_some() || tool.comparison.as_deref() != Some("newer") {
            continue;
        }
        let Some(target) = tool
            .latest_release
            .as_ref()
            .and_then(|release| release.fingerprint(&config.vendor).ok())
        else {
            continue;
        };
        let key = format!("tool:{}", tool.tool);
        // Provider versions carry no comparable date: count from first sight.
        let since = previous
            .into_iter()
            .flat_map(|p| &p.items)
            .find(|i| i.key == key && i.to == tool.latest_version)
            .and_then(|i| i.since)
            .unwrap_or(now);
        set.items.push(PendingItem {
            key,
            kind: "tool".into(),
            name: tool.tool.to_string(),
            from: tool.installed_version.clone(),
            to: tool.latest_version.clone(),
            target: Some(target),
            from_at: None,
            to_at: None,
            channel: "provider".into(),
            behind_days: Some(now.saturating_sub(since) / DAY),
            since: Some(since),
        });
    }
}

/// Everything an update would advance now, from local evidence only.
pub fn compute(config: &Config, now: u64, previous: Option<&PendingSet>) -> PendingSet {
    let mut set = PendingSet {
        schema_version: SCHEMA_VERSION,
        id: String::new(),
        checked_at: last_check(config).ok().flatten().map(|r| r.at),
        items: Vec::new(),
        waiting: Vec::new(),
        errors: Vec::new(),
    };
    inputs(config, now, &mut set);
    packages(config, now, &mut set);
    tools(config, now, previous, &mut set);
    set.items.sort_by(|a, b| {
        b.behind_days
            .unwrap_or(0)
            .cmp(&a.behind_days.unwrap_or(0))
            .then_with(|| a.key.cmp(&b.key))
    });
    set.waiting.sort_by_key(|w| w.eligible_at);
    set.errors.truncate(64);
    set.id = identity(&set.items);
    set
}

/// The `check` job: record the check and publish what is pending.
pub fn run(config: &Config, status: &mut Status) -> Result<i32> {
    status.phase(Phase::Checking)?;
    let now = crate::job::now();
    let previous = load(config).unwrap_or_else(|error| {
        eprintln!("Previous pending set unreadable: {error:#}");
        None
    });
    record_check(config, now).context("record the check")?;
    let set = compute(config, now, previous.as_ref());
    publish(config, &set)?;
    status.phase(if set.items.is_empty() {
        Phase::Current
    } else {
        Phase::Available
    })?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::{compute, due, record_check};
    use crate::test_packages::{candidate, record, register};
    use serde_json::json;

    #[test]
    fn checks_run_once_per_boot_then_daily_and_never_need_a_build() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        std::fs::create_dir_all(&config.state_directory).unwrap();
        let boot = super::boot_id().unwrap();
        assert!(due(&config, 1000, &boot).unwrap());
        record_check(&config, 1000).unwrap();
        assert!(!due(&config, 1000 + 3600, &boot).unwrap());
        assert!(due(&config, 1000 + 3600, "another boot").unwrap());
        assert!(due(&config, 1000 + config.check_seconds, &boot).unwrap());
        assert_eq!(
            std::fs::read_to_string(config.state_directory.join("delayed/last-check")).unwrap(),
            "1000\n"
        );
    }

    #[test]
    fn pending_set_lists_eligible_inputs_and_packages_largest_count_first() {
        let root = tempfile::tempdir().unwrap();
        let mut config = crate::test_config::config(root.path());
        register(&mut config, &["stable"]);
        record(&config, &[candidate("1.0", 10), candidate("2.0", 30)]);
        std::fs::create_dir_all(&config.flake_directory).unwrap();
        let rev = |c: &str| c.repeat(40);
        let lock = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"n","hm":"h"}},
            "n":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
                "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev("a"),"lastModified":10*86400}},
            "h":{"original":{"type":"github","owner":"nix-community","repo":"home-manager"},
                "locked":{"type":"github","owner":"nix-community","repo":"home-manager","rev":rev("b"),"lastModified":20*86400}}}});
        crate::fs::write_json(&config.flake_directory.join("flake.lock"), &lock, 0o644).unwrap();
        let mut ledger = crate::upstream::Ledger::default();
        let observed = |owner: &str, repo: &str, c: &str, day: u64| json!({"type":"github","owner":owner,"repo":repo,"rev":rev(c),"lastModified":day*86400,"narHash":"sha256-x"});
        ledger
            .record(
                "nixpkgs",
                "github:NixOS/nixpkgs/nixos-26.05",
                &observed("NixOS", "nixpkgs", "c", 50),
                20 * 86400,
            )
            .unwrap();
        ledger
            .record(
                "hm",
                "github:nix-community/home-manager",
                &observed("nix-community", "home-manager", "d", 31),
                31 * 86400,
            )
            .unwrap();
        ledger.save(&config.packages_directory()).unwrap();
        let set = compute(&config, 32 * 86400, None);
        let keys: Vec<_> = set
            .items
            .iter()
            .map(|i| (i.key.as_str(), i.behind_days))
            .collect();
        // The package's 2.0 is still waiting; 1.0 is eligible and not installed.
        assert_eq!(
            keys,
            [("input:nixpkgs", Some(40)), ("package:editor", Some(22))]
        );
        assert_eq!(set.items[0].name, "NixOS");
        assert_eq!(set.items[0].to.as_deref(), Some("ccccccc"));
        let waiting: Vec<_> = set.waiting.iter().map(|w| w.key.as_str()).collect();
        assert_eq!(waiting, ["input:hm"]);
        assert_eq!(
            set.id,
            shelllist_update_status::pending::identity(&set.items)
        );
        assert_eq!(set.encode().map(|_| ()).ok(), Some(()));
        // An unreadable lock is an error entry, never a hidden or failed check.
        std::fs::remove_file(config.flake_directory.join("flake.lock")).unwrap();
        let partial = compute(&config, 32 * 86400, None);
        assert_eq!(partial.items.len(), 1);
        assert!(partial.errors[0].starts_with("Base inputs:"));
    }
}
