//! The owner's Update. It advances only the items of one published plan, builds
//! the approved configuration against the lock its approving rebuild deployed,
//! and switches immediately. Nothing changes on the system before the switch,
//! a failure names its blocker and offers the plan without it, and nothing is
//! ever retried automatically.
//!
//! Authorization boundary: the configuration and every local project are
//! exactly what the last sudo-authorized rebuild approved and deployed. The
//! configuration is the approved commit, verified against the approval's
//! source identity; local projects are the immutable store copies recorded in
//! the deployed lock. Only remote inputs (to observed eligible revisions),
//! eligible package selections and AI tools move.
use crate::{
    config::Config,
    deployed, fs,
    job::{Job, Phase, Status, now},
    package_plan, pending,
    system::System,
    transaction::{self, Approval, Transaction},
    upstream,
    vendor::{self, Operation, Tool},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shelllist_update_status::pending::{PendingItem, PendingSet, identity};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const ATTEMPT: &str = "update/attempt.json";

/// The item an update could not move, and why.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Blocker {
    /// Pending item key the failure is attributed to; the plan without it is offered.
    pub item: Option<String>,
    pub name: Option<String>,
    /// The derivation that failed to build, without its store hash.
    pub derivation: Option<String>,
    /// A configured lock the failed derivation belongs to.
    pub lock: Option<String>,
    pub reason: String,
}

/// The last Update request, public so the panel can follow it across a
/// Shelllist restart caused by the switch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attempt {
    pub schema_version: u32,
    pub plan: String,
    pub items: Vec<PendingItem>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    /// `running`, `activated`, `partial`, `failed`, `refused` or `interrupted`.
    pub outcome: String,
    /// `versions`, `evaluate and build`, `switch`, `tools`, `desktop` or `done`.
    pub step: String,
    /// Whether a system generation or independent tool profile changed.
    pub changed: bool,
    pub error: Option<String>,
    pub blocker: Option<Blocker>,
    pub system_before: Option<String>,
    pub system_after: Option<String>,
    pub restart_needed: Option<bool>,
}

pub fn last_attempt(config: &Config) -> Option<Attempt> {
    fs::read_json(&config.state_directory.join(ATTEMPT))
        .ok()
        .flatten()
}

fn save(config: &Config, attempt: &Attempt) -> Result<()> {
    let path = config.state_directory.join(ATTEMPT);
    fs::private_directory(path.parent().context("attempt has no parent")?)?;
    fs::write_json(&path, attempt, 0o644)
}

/// A selectable set of pending items. `without` names the excluded blocker.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Plan {
    pub id: String,
    pub without: Option<String>,
    pub items: Vec<PendingItem>,
}

/// Every plan the worker would accept now: the whole set and, after a failure
/// attributed to one item, the set without that item.
pub fn plans(set: &PendingSet, attempt: Option<&Attempt>) -> Vec<Plan> {
    if set.items.is_empty() {
        return Vec::new();
    }
    let mut plans = vec![Plan {
        id: set.id.clone(),
        without: None,
        items: set.items.clone(),
    }];
    if let Some(key) = attempt
        .filter(|a| a.outcome == "failed" && a.plan == set.id && a.step == "evaluate and build")
        .and_then(|a| a.blocker.as_ref()?.item.clone())
        && set.items.len() > 1
        && set.items.iter().any(|i| i.key == key)
    {
        let items: Vec<_> = set.items.iter().filter(|i| i.key != key).cloned().collect();
        plans.push(Plan {
            id: identity(&items),
            without: Some(key),
            items,
        });
    }
    plans
}

/// An interrupted update transaction or generation rollback left its journal.
/// The worker recovers it first under the deployment lock (`Job::Recover`,
/// any system job, or a rebuild's `recover-deployment`).
pub fn recovery_pending(config: &Config) -> bool {
    Transaction::path(config).exists() || config.state_directory.join("rollback.json").exists()
}

/// The approval an Update builds from, or why it cannot run now, named for the panel.
pub fn refusal(config: &Config) -> Result<Approval, String> {
    if recovery_pending(config) {
        return Err("An earlier deployment needs recovery; recover it or run rebuild".into());
    }
    let approval = transaction::read_approval(config)
        .map_err(|e| format!("The approved baseline is unreadable: {e:#}"))?
        .ok_or("No approved rebuild yet; run rebuild once")?;
    let deployed = approval
        .deployed_lock
        .as_deref()
        .ok_or("The last rebuild did not record its deployed sources; run rebuild once")?;
    deployed::load(config, deployed)
        .map_err(|error| format!("The approved deployed sources are unavailable: {error:#}"))?;
    let active = std::fs::canonicalize(&config.active_system)
        .map_err(|e| format!("The running system is unreadable: {e}"))?;
    if active != approval.system {
        return Err(
            "The running system is not the last approved rebuild (rolled back or switched by hand); run rebuild"
                .into(),
        );
    }
    let profile = std::fs::canonicalize(&config.system_profile)
        .map_err(|e| format!("The next boot target is unreadable: {e}"))?;
    if profile != active {
        return Err("The next boot target differs from the running system; run rebuild".into());
    }
    let live = fs::file_hash(&config.flake_directory.join("flake.lock"))
        .map_err(|e| format!("flake.lock is unreadable: {e:#}"))?;
    if live != approval.lock_hash {
        return Err("flake.lock changed since the last rebuild; run rebuild or revert it".into());
    }
    Ok(approval)
}

/// `NAME-VERSION` of the first derivation a build error reports as failed.
pub fn failed_derivation(error: &str) -> Option<String> {
    let path = failed_derivation_path(error)?;
    path.strip_prefix("/nix/store/")?
        .get(33..)?
        .strip_suffix(".drv")
        .map(str::to_owned)
}

fn failed_derivation_path(error: &str) -> Option<&str> {
    error
        .lines()
        .filter(|line| line.contains("failed") || line.contains("Cannot build"))
        .find_map(|line| {
            let start = line.find("/nix/store/")?;
            let rest = &line[start..];
            let path = &rest[..rest.find(".drv")? + ".drv".len()];
            let name = path.strip_prefix("/nix/store/")?;
            (name.as_bytes().get(32) == Some(&b'-')).then_some(path)
        })
}

fn named(derivation: &str, name: &str) -> bool {
    derivation == name
        || derivation.strip_prefix(name).is_some_and(|rest| {
            rest.starts_with('-') && rest[1..].starts_with(|c: char| c.is_ascii_digit())
        })
}

/// Name the failing derivation or lock. Offer an exclusion only when the
/// failure names a selected package, or the attempt contained one item.
pub fn blocker(config: &Config, error: &str, items: &[PendingItem]) -> Blocker {
    let derivation = failed_derivation(error);
    let lock = derivation.as_deref().and_then(|d| {
        let policies = package_plan::policies(config)
            .map(|p| p.1)
            .unwrap_or_default();
        crate::locks::report(config, &policies, &[])
            .ok()?
            .into_iter()
            .find(|lock| named(d, &lock.name))
    });
    let item = failed_derivation_path(error)
        .and_then(|failed| {
            items
                .iter()
                .find(|i| i.kind == "package" && i.target.as_deref() == Some(failed))
        })
        .or_else(|| (items.len() == 1).then(|| &items[0]));
    let first = error
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("error:"))
        .or_else(|| error.lines().next())
        .unwrap_or("unknown error");
    let reason = match (&derivation, &lock) {
        (Some(d), Some(lock)) => format!(
            "{d} failed to build; it is a configured {} ({})",
            lock.kind.replace('-', " "),
            lock.file.as_deref().unwrap_or("configuration")
        ),
        (Some(d), None) => format!("{d} failed to build"),
        _ => first.chars().take(300).collect(),
    };
    Blocker {
        item: item.map(|i| i.key.clone()),
        name: item.map(|i| i.name.clone()),
        derivation,
        lock: lock.map(|l| l.name),
        reason,
    }
}

/// The eligible observation of every selected base input.
fn input_observations(
    config: &Config,
    approved_lock: &Value,
    items: &[&PendingItem],
    at: u64,
) -> Result<Vec<(String, upstream::Observation)>> {
    let ledger = upstream::Ledger::load(&config.packages_directory())?;
    let inputs = upstream::root_inputs(approved_lock, &config.manual_inputs)?;
    let mut result = Vec::new();
    for item in items {
        let name = item.key.strip_prefix("input:").context("not an input")?;
        let input = inputs
            .iter()
            .find(|i| i.name == name)
            .with_context(|| format!("{name} is not an approved remote input"))?;
        let record = ledger
            .inputs
            .get(name)
            .with_context(|| format!("{name} has no observation"))?;
        let eligible = upstream::describe(input, Some(record), config.delay_seconds, at)
            .eligible
            .filter(|point| Some(&point.revision) == item.target.as_ref())
            .with_context(|| {
                format!(
                    "{name}: the eligible revision or its source changed; refresh and try again"
                )
            })?;
        let observation = record
            .observations
            .iter()
            .find(|o| o.revision == eligible.revision)
            .context("eligible revision missing from the ledger")?
            .clone();
        result.push((name.to_owned(), observation));
    }
    Ok(result)
}

/// The package plan for this update. Excluded packages keep exactly the
/// selection the running system installed.
fn package_selection(
    config: &Config,
    approved: &Path,
    items: &[&PendingItem],
    at: u64,
) -> Result<(package_plan::Plan, Option<package_plan::Plan>, Vec<String>)> {
    let mut plan = package_plan::make(config, at)?;
    let installed = pending::installed_plan(approved);
    let (_, policies) = package_plan::policies(config)?;
    let selections = items.iter().filter(|i| i.kind == "package");
    let mut allowed = std::collections::BTreeSet::new();
    for item in selections {
        let name = item.key.strip_prefix("package:").context("not a package")?;
        ensure!(
            plan.selections
                .iter()
                .any(|candidate| candidate.package == name
                    && Some(&candidate.derivation) == item.target.as_ref()),
            "{name}: the eligible package changed; refresh and try again"
        );
        allowed.insert(name);
    }
    let excluded = policies
        .into_iter()
        .map(|p| p.package)
        .filter(|name| !allowed.contains(name.as_str()))
        .collect::<Vec<_>>();
    plan.selections
        .retain(|c| allowed.contains(c.package.as_str()));
    plan.selections.extend(
        installed
            .iter()
            .flat_map(|p| &p.selections)
            .filter(|c| excluded.contains(&c.package))
            .cloned(),
    );
    plan.selections.sort_by(|a, b| a.package.cmp(&b.package));
    package_plan::verify_excluding(config, &plan, at, installed.as_ref(), &excluded)?;
    Ok((plan, installed, excluded))
}

pub(crate) async fn run(system: &mut System<'_>, plan_id: &str) -> Result<()> {
    let config = system.config;
    system.status.phase(Phase::Checking)?;
    let at = now();
    let previous = last_attempt(config);
    let set = pending::compute(config, at, pending::load(config).ok().flatten().as_ref());
    let plan = plans(&set, previous.as_ref())
        .into_iter()
        .find(|p| p.id == plan_id);
    let mut attempt = Attempt {
        schema_version: 1,
        plan: plan_id.to_owned(),
        items: plan.as_ref().map(|p| p.items.clone()).unwrap_or_default(),
        started_at: at,
        finished_at: None,
        outcome: "running".into(),
        step: "versions".into(),
        changed: false,
        error: None,
        blocker: None,
        system_before: std::fs::canonicalize(&config.active_system)
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
        system_after: None,
        restart_needed: None,
    };
    let refused = match (refusal(config), plan) {
        (Err(reason), _) => Err(reason),
        (Ok(_), None) => Err(
            "The pending updates changed since they were shown; refresh and try again".to_owned(),
        ),
        (Ok(approval), Some(plan)) => Ok((approval, plan)),
    };
    let (approval, plan) = match refused {
        Ok(admitted) => admitted,
        Err(reason) => {
            system.status.phase(Phase::Blocked)?;
            attempt.outcome = "refused".into();
            attempt.finished_at = Some(now());
            attempt.error = Some(reason.clone());
            save(config, &attempt)?;
            bail!(reason);
        }
    };
    save(config, &attempt)?;
    let result = apply(system, &approval, &plan, &mut attempt).await?;
    finish(config, &mut attempt, &result, &plan.items);
    save(config, &attempt)?;
    // The pending set the panel and tray read reflects the new system.
    let after = pending::compute(config, now(), Some(&set));
    if let Err(error) = pending::publish(config, &after) {
        eprintln!("Pending set not published: {error:#}");
    }
    result?;
    system.status.phase(Phase::Activated)
}

/// The plan's system items, then its tools, then the session refresh a switch
/// needs. The outer error is an unsaved attempt record after a switch.
async fn apply(
    system: &mut System<'_>,
    approval: &Approval,
    plan: &Plan,
    attempt: &mut Attempt,
) -> Result<Result<()>> {
    let config = system.config;
    let base: Vec<&PendingItem> = plan
        .items
        .iter()
        .filter(|i| i.kind == "input" || i.kind == "package")
        .collect();
    let tools: BTreeMap<Tool, String> = plan
        .items
        .iter()
        .filter_map(|i| {
            Some((
                i.key.strip_prefix("tool:")?.parse().ok()?,
                i.target.clone()?,
            ))
        })
        .collect();
    let result = async {
        if !base.is_empty() {
            system_update(system, approval, &base, attempt).await?;
        }
        if !tools.is_empty() {
            attempt.step = "tools".into();
            save(config, attempt)?;
            tool_update(config, system.runner, tools, attempt).await?;
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if attempt.system_after.is_none() {
        return Ok(result);
    }
    attempt.step = "desktop".into();
    save(config, attempt)?;
    let desktop = refresh_desktop(config, system.runner)
        .await
        .context("The system switched, but the Shelllist session could not be refreshed");
    Ok(match (result, desktop) {
        (Ok(()), desktop) => desktop,
        (failed, Ok(())) => failed,
        (Err(update), Err(desktop)) => Err(anyhow!("{update:#}; {desktop:#}")),
    })
}

/// Record how the attempt ended and, for a build failure, what blocked it.
fn finish(config: &Config, attempt: &mut Attempt, result: &Result<()>, items: &[PendingItem]) {
    attempt.finished_at = Some(now());
    attempt.restart_needed = crate::generations::restart(
        &config.active_system,
        Path::new("/run/booted-system"),
    )["needed"]
        .as_bool();
    let Err(error) = result else {
        attempt.outcome = "activated".into();
        attempt.step = "done".into();
        return;
    };
    let text = format!("{error:#}");
    attempt.outcome = if attempt.changed || Transaction::path(config).exists() {
        "partial"
    } else {
        "failed"
    }
    .into();
    attempt.error = Some(text.chars().take(4000).collect());
    if attempt.step == "evaluate and build" {
        attempt.blocker = Some(blocker(config, &text, items));
    }
}

async fn refresh_desktop(config: &Config, runner: &crate::process::Runner) -> Result<()> {
    use std::os::unix::fs::FileTypeExt;
    if !nix::unistd::geteuid().is_root() {
        return Ok(());
    }
    let runtime = format!("/run/user/{}", config.user()?.uid);
    let bus = format!("{runtime}/bus");
    if !std::fs::symlink_metadata(&bus).is_ok_and(|m| m.file_type().is_socket()) {
        return Ok(());
    }
    let runtime_env = format!("XDG_RUNTIME_DIR={runtime}");
    let bus_env = format!("DBUS_SESSION_BUS_ADDRESS=unix:path={bus}");
    let mut runner = runner.clone();
    runner.timeout = std::time::Duration::from_secs(30);
    let systemctl = |args: Vec<&str>| {
        let mut command = vec![
            runtime_env.clone(),
            bus_env.clone(),
            "systemctl".into(),
            "--user".into(),
        ];
        command.extend(args.into_iter().map(str::to_owned));
        let runner = &runner;
        async move { crate::source::as_user(runner, config, "env", &command).await }
    };
    if let Err(error) = systemctl(vec!["--quiet", "is-active", "graphical-session.target"]).await {
        if error
            .downcast_ref::<crate::process::CommandFailure>()
            .is_some_and(|e| e.code == Some(3))
        {
            return Ok(());
        }
        return Err(error);
    }
    systemctl(vec!["daemon-reload"]).await?;
    // The same user services the interactive rebuild refreshes.
    let units = [
        "app-daemon.service",
        "bar-daemon.service",
        "update-daemon.service",
        "notification-daemon.service",
        "power-daemon.service",
        "compositor-daemon.service",
        "activity-daemon.service",
        "bt-daemon.service",
        "clip-daemon.service",
        "nm-daemon.service",
    ];
    let mut restart = vec!["restart"];
    restart.extend(units);
    let daemons = systemctl(restart).await;
    let shelllist = systemctl(vec!["restart", "shelllist.service"]).await;
    daemons?;
    shelllist?;
    for unit in units.into_iter().chain(["shelllist.service"]) {
        systemctl(vec!["--quiet", "is-active", unit])
            .await
            .with_context(|| format!("{unit} is inactive after the switch"))?;
    }
    Ok(())
}

async fn system_update(
    system: &mut System<'_>,
    approval: &Approval,
    items: &[&PendingItem],
    attempt: &mut Attempt,
) -> Result<()> {
    let config = system.config;
    let prepared = prepare(system, approval, items, attempt.started_at).await?;

    attempt.step = "evaluate and build".into();
    save(config, attempt)?;
    system.status.phase(Phase::Building)?;
    let built = build(system, &prepared.stage).await?;

    attempt.step = "switch".into();
    save(config, attempt)?;
    system.status.phase(Phase::Staging)?;
    switch(system, approval, &prepared, &built).await?;
    attempt.changed = true;
    attempt.system_after = Some(built.to_string_lossy().into_owned());
    fs::remove(&Transaction::path(config))?;
    if let Err(error) = crate::generations::capture(config, system.runner, &built).await {
        eprintln!("Generation dependency inventory unavailable: {error:#}");
    }
    Ok(())
}

/// The approved configuration staged with the advanced build lock and package
/// plan, plus the live lock the switch records.
struct Prepared {
    stage: crate::source::Stage,
    live_lock: Vec<u8>,
    plan: package_plan::Plan,
    installed: Option<package_plan::Plan>,
    excluded: Vec<String>,
}

async fn prepare(
    system: &System<'_>,
    approval: &Approval,
    items: &[&PendingItem],
    at: u64,
) -> Result<Prepared> {
    let config = system.config;
    let inputs: Vec<&PendingItem> = items
        .iter()
        .copied()
        .filter(|i| i.kind == "input")
        .collect();
    // The approved commit, whatever the working tree holds now.
    let stage = system
        .source()
        .stage_revision(&approval.revision)
        .await
        .context("The approved configuration revision cannot be read; run rebuild")?;
    ensure!(
        stage.identity()? == approval.source_hash,
        "The approved configuration commit no longer has the approved content; run rebuild"
    );
    let deployed_hash = approval
        .deployed_lock
        .as_deref()
        .context("no deployed lock")?;
    let mut build: Value = serde_json::from_slice(&deployed::load(config, deployed_hash)?)?;
    let live_bytes = fs::read_regular(&config.flake_directory.join("flake.lock"))?;
    ensure!(
        fs::hash(&live_bytes) == approval.lock_hash,
        "flake.lock changed during the update"
    );
    let mut live: Value = serde_json::from_slice(&live_bytes)?;
    let observations = input_observations(config, &live, &inputs, at)?;
    let (plan, installed, excluded) = package_selection(config, &approval.system, items, at)?;
    deployed::validate(&build, &live)?;
    deployed::advance(&mut build, &mut live, &observations)?;
    deployed::validate(&build, &live)?;
    let live_lock = if observations.is_empty() {
        live_bytes
    } else {
        let mut bytes = serde_json::to_vec_pretty(&live)?;
        bytes.push(b'\n');
        bytes
    };
    stage.replace_lock(&serde_json::to_vec_pretty(&build)?)?;
    package_plan::inject(&stage.path, &plan)?;
    // The new system records the same deployed local sources as the running one.
    if let Ok(sources) = std::fs::canonicalize(
        config
            .active_system
            .join("etc/shelllist/local-sources.json"),
    )
    .and_then(std::fs::read)
    {
        fs::atomic_write(&stage.path.join(".update-sources.json"), &sources, 0o644)?;
    }
    Ok(Prepared {
        stage,
        live_lock,
        plan,
        installed,
        excluded,
    })
}

async fn build(system: &System<'_>, stage: &crate::source::Stage) -> Result<PathBuf> {
    let update = system.config.state_directory.join("update");
    fs::private_directory(&update)?;
    let link = update.join("build");
    system
        .build_system(stage, &["--out-link".as_ref(), link.as_os_str()])
        .await?;
    let built = std::fs::canonicalize(update.join("build-1"))?;
    ensure!(
        transaction::is_switchable(&built),
        "the built system is not switchable"
    );
    system.runner.check_cancelled()?;
    Ok(built)
}

/// Stage the built system; a failure before commit restores the previous one.
async fn switch(
    system: &mut System<'_>,
    approval: &Approval,
    prepared: &Prepared,
    built: &Path,
) -> Result<()> {
    let config = system.config;
    let mut candidate = transaction::approval(
        approval.revision.clone(),
        built.to_owned(),
        &prepared.live_lock,
        approval.source_hash.clone(),
    );
    candidate.deployed_lock = Some(
        deployed::record(
            config,
            system.runner,
            &prepared.stage.lock()?,
            &prepared.live_lock,
        )
        .await?,
    );
    package_plan::verify_excluding(
        config,
        &prepared.plan,
        now(),
        prepared.installed.as_ref(),
        &prepared.excluded,
    )?;
    let mut tx = Transaction::begin_switch(config, candidate, approval)?;
    if let Err(error) = tx.stage(config, system.runner, &prepared.live_lock).await {
        let durable = Transaction::load(config)?.context("transaction disappeared")?;
        if durable.phase != transaction::Phase::Committed {
            system.status.phase(Phase::Recovering).ok();
            durable
                .rollback(config, system.runner)
                .await
                .context("rollback failed; persistent transaction retained")?;
            return Err(error.context("switch failed; the previous system was restored"));
        }
    }
    Ok(())
}

async fn tool_update(
    config: &Config,
    runner: &crate::process::Runner,
    tools: BTreeMap<Tool, String>,
    attempt: &mut Attempt,
) -> Result<()> {
    let operation = Operation::Apply(tools);
    let job = Job::Vendor(operation.clone());
    let Some((_lock, mut status)) = Status::start(&config.state_directory, &job)? else {
        bail!("An AI-tool update is already running");
    };
    status.notification_owner = config.notification_owner;
    let client = vendor::discovery::Http::new(&config.vendor.ca_bundle, runner)?;
    let outcome = vendor::batch(config, runner, &mut status, &operation, Some(&client)).await;
    let (outcome, result) = match outcome {
        Ok(outcome) if outcome.exit_code == 0 => (outcome, Ok(())),
        Ok(outcome) => {
            let error = outcome
                .error
                .clone()
                .unwrap_or_else(|| "AI-tool update failed".into());
            (outcome, Err(anyhow!(error)))
        }
        Err(error) => (
            crate::job::Outcome {
                exit_code: 1,
                status_code: 1,
                error: Some(format!("{error:#}")),
            },
            Err(error),
        ),
    };
    attempt.changed |= status.components.iter().any(|component| component.changed);
    status.finish_report(outcome)?;
    result
}

/// Only reboot into the active, fully deployed system when it needs a reboot.
pub async fn reboot(config: &Config, runner: &crate::process::Runner) -> Result<()> {
    let Some(_held) = fs::lock(&config.deployment_lock, false)? else {
        bail!("A rebuild or update is running; reboot when it finishes");
    };
    ensure!(
        !recovery_pending(config),
        "An interrupted deployment needs recovery before reboot"
    );
    let active =
        std::fs::canonicalize(&config.active_system).context("Active system unreadable")?;
    let profile =
        std::fs::canonicalize(&config.system_profile).context("System profile unreadable")?;
    ensure!(
        active == profile,
        "The active system is not the next boot target"
    );
    let booted = std::fs::canonicalize("/run/booted-system").context("Booted system unreadable")?;
    ensure!(
        crate::generations::restart(&active, &booted)["needed"] == true,
        "The active system does not need a reboot"
    );
    runner
        .run(
            "systemctl",
            &["--no-block", "--check-inhibitors=yes", "reboot"],
        )
        .await?;
    Ok(())
}

pub fn attempt_path(config: &Config) -> PathBuf {
    config.state_directory.join(ATTEMPT)
}

#[cfg(test)]
mod tests {
    use super::{Attempt, Blocker, failed_derivation, named, plans};
    use shelllist_update_status::pending::{PendingItem, PendingSet, identity};

    fn item(key: &str) -> PendingItem {
        PendingItem {
            key: key.into(),
            kind: key.split(':').next().unwrap().into(),
            name: key.into(),
            from: None,
            to: Some("b".into()),
            target: None,
            from_at: None,
            to_at: None,
            channel: "stable".into(),
            behind_days: Some(1),
            since: None,
        }
    }

    #[test]
    fn a_failure_offers_the_plan_without_its_blocker_and_nothing_else() {
        let items = vec![item("input:nixpkgs"), item("tool:codex")];
        let set = PendingSet {
            schema_version: 1,
            id: identity(&items),
            checked_at: None,
            items,
            waiting: vec![],
            errors: vec![],
        };
        assert_eq!(plans(&set, None).len(), 1);
        let failed = Attempt {
            schema_version: 1,
            plan: set.id.clone(),
            items: set.items.clone(),
            started_at: 1,
            finished_at: Some(2),
            outcome: "failed".into(),
            step: "evaluate and build".into(),
            changed: false,
            error: None,
            blocker: Some(Blocker {
                item: Some("input:nixpkgs".into()),
                ..Blocker::default()
            }),
            system_before: None,
            system_after: None,
            restart_needed: None,
        };
        let offered = plans(&set, Some(&failed));
        assert_eq!(offered.len(), 2);
        assert_eq!(offered[1].without.as_deref(), Some("input:nixpkgs"));
        assert_eq!(offered[1].id, identity(&[item("tool:codex")]));
        let refused = Attempt {
            outcome: "refused".into(),
            ..failed
        };
        assert_eq!(plans(&set, Some(&refused)).len(), 1);
    }

    #[test]
    fn build_errors_name_the_failed_derivation() {
        let error = "error: builder for '/nix/store/0123456789abcdfghijklmnpqrsvwxyz-tuigreet-0.9.1.drv' failed with exit code 1;\n       last 10 log lines:";
        assert_eq!(failed_derivation(error).as_deref(), Some("tuigreet-0.9.1"));
        assert_eq!(failed_derivation("error: attribute 'x' missing"), None);
        assert!(named("tuigreet-0.9.1", "tuigreet"));
        assert!(named("linux-6.18.64", "linux"));
        assert!(!named("linux-firmware-2026", "linux"));
        assert!(!named("google-chrome-142.0", "google"));
    }
}
