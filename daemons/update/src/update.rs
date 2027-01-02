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
    building::{self, Wanted, may_build},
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
use serde_json::Value;
use shelllist_daemon_tokio::frames::say;
use shelllist_update_status::pending::identity;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
pub use update_api::pending::{
    Attempt, AttemptOutcome, AttemptStep, Blocker, PendingItem, PendingSet, Plan,
};
use update_api::refusals::{NotStarted, WhyNot};

pub const ATTEMPT: &str = "update/attempt.json";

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
        .filter(|a| {
            a.outcome == AttemptOutcome::Failed && a.plan == set.id && a.step == AttemptStep::Build
        })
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

/// Why nothing can be updated now: what it is, and the sentence for the record of the run.
#[derive(Debug)]
pub struct Refusal {
    pub why: WhyNot,
    pub text: String,
}
impl Refusal {
    fn new(why: WhyNot, text: impl Into<String>) -> Self {
        let text = text.into();
        Self { why, text }
    }
    /// With what came in the way of finding it out.
    fn because(why: WhyNot, text: &str, error: impl Into<anyhow::Error>) -> Self {
        Self::new(why, format!("{text}: {:#}", error.into()))
    }
}

/// The approval an Update builds from, or why it cannot run now.
pub fn refusal(config: &Config) -> Result<Approval, Refusal> {
    use WhyNot::*;
    if recovery_pending(config) {
        let text = "An earlier deployment needs recovery; recover it or run rebuild";
        return Err(Refusal::new(NeedsRecovery, text));
    }
    let approval = transaction::read_approval(config)
        .map_err(|error| {
            Refusal::because(
                BaselineUnreadable,
                "The approved baseline is unreadable",
                error,
            )
        })?
        .ok_or_else(|| Refusal::new(NoBaseline, "No approved rebuild yet; run rebuild once"))?;
    let deployed = approval.deployed_lock.as_deref().ok_or_else(|| {
        let text = "The last rebuild did not record its deployed sources; run rebuild once";
        Refusal::new(SourcesNotRecorded, text)
    })?;
    deployed::load(config, deployed).map_err(|error| {
        let text = "The approved deployed sources are unavailable";
        Refusal::because(SourcesUnavailable, text, error)
    })?;
    let active = std::fs::canonicalize(&config.active_system).map_err(|error| {
        Refusal::because(SystemUnreadable, "The running system is unreadable", error)
    })?;
    if active != approval.system {
        let text = "The running system is not the last approved rebuild (rolled back or switched by hand); run rebuild";
        return Err(Refusal::new(OtherSystem, text));
    }
    let profile = std::fs::canonicalize(&config.system_profile).map_err(|error| {
        Refusal::because(
            NextBootUnreadable,
            "The next boot target is unreadable",
            error,
        )
    })?;
    if profile != active {
        let text = "The next boot target differs from the running system; run rebuild";
        return Err(Refusal::new(OtherNextBoot, text));
    }
    let live = fs::file_hash(&config.flake_directory.join("flake.lock"))
        .map_err(|error| Refusal::because(LockUnreadable, "flake.lock is unreadable", error))?;
    if live != approval.lock_hash {
        let text = "flake.lock changed since the last rebuild; run rebuild or revert it";
        return Err(Refusal::new(LockChanged, text));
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
        outcome: AttemptOutcome::Running,
        step: AttemptStep::Versions,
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
        (Err(refusal), _) => Err(refusal.text),
        (Ok(_), None) => Err(
            "The pending updates changed since they were shown; refresh and try again".to_owned(),
        ),
        (Ok(approval), Some(plan)) => Ok((approval, plan)),
    };
    let (approval, plan) = match refused {
        Ok(admitted) => admitted,
        Err(reason) => {
            system.status.phase(Phase::Blocked)?;
            attempt.outcome = AttemptOutcome::Refused;
            attempt.finished_at = Some(now());
            attempt.error = Some(reason.clone());
            save(config, &attempt)?;
            bail!(reason);
        }
    };
    save(config, &attempt)?;
    let result = apply(system, &approval, &plan, &mut attempt).await;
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

/// The items of the system, then the tools. What is installed is used when everything starts
/// again: an update restarts neither the shell nor a daemon.
async fn apply(
    system: &mut System<'_>,
    approval: &Approval,
    plan: &Plan,
    attempt: &mut Attempt,
) -> Result<()> {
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
            let tool = vendor::parse_tool(i.key.strip_prefix("tool:")?).ok()?;
            Some((tool, i.target.clone()?))
        })
        .collect();
    if !base.is_empty() {
        system_update(system, approval, &base, attempt).await?;
    }
    if !tools.is_empty() {
        attempt.step = AttemptStep::Tools;
        save(config, attempt)?;
        tool_update(config, system.runner, tools, attempt).await?;
    }
    Ok(())
}

/// Record how the attempt ended and, for a build failure, what blocked it.
fn finish(config: &Config, attempt: &mut Attempt, result: &Result<()>, items: &[PendingItem]) {
    attempt.finished_at = Some(now());
    let booted = Path::new("/run/booted-system");
    let restart = crate::generations::restart(&config.active_system, booted);
    attempt.restart_needed = Some(restart.needed);
    let Err(error) = result else {
        attempt.outcome = AttemptOutcome::Activated;
        attempt.step = AttemptStep::Done;
        return;
    };
    let text = format!("{error:#}");
    attempt.outcome = if attempt.changed || Transaction::path(config).exists() {
        AttemptOutcome::Partial
    } else {
        AttemptOutcome::Failed
    };
    attempt.error = Some(text.chars().take(4000).collect());
    if attempt.step == AttemptStep::Build {
        attempt.blocker = Some(blocker(config, &text, items));
    }
}

async fn system_update(
    system: &mut System<'_>,
    approval: &Approval,
    items: &[&PendingItem],
    attempt: &mut Attempt,
) -> Result<()> {
    let config = system.config;
    // A setting that cannot be read takes nothing away from a person.
    let chosen = building::chosen(config).unwrap_or_default();
    let power = building::power(system.runner).await;
    ensure!(
        may_build(Wanted::ByHand, chosen, power),
        "the update waits for mains power"
    );
    let prepared = prepare(system, approval, items, attempt.started_at).await?;

    attempt.step = AttemptStep::Build;
    save(config, attempt)?;
    system.status.phase(Phase::Building)?;
    let directory = config.state_directory.join("update");
    let built = build(system, &prepared.stage, &directory).await?;

    attempt.step = AttemptStep::Switch;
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

/// Builds into the links `build` and `build-1` of `directory`, and the second is the system.
async fn build(
    system: &System<'_>,
    stage: &crate::source::Stage,
    directory: &Path,
) -> Result<PathBuf> {
    fs::private_directory(directory)?;
    let link = directory.join("build");
    system
        .build_system(stage, &["--out-link".as_ref(), link.as_os_str()])
        .await?;
    let built = std::fs::canonicalize(directory.join("build-1"))?;
    ensure!(
        transaction::is_switchable(&built),
        "the built system is not switchable"
    );
    system.runner.check_cancelled()?;
    Ok(built)
}

/// What was built ahead: a folder for each plan that was tried.
const AHEAD: &str = "update/ahead";

/// Builds the system of the pending plan, where that was chosen, and installs nothing, so that
/// an update finds it built. Each plan is tried once. Tools are not built: they are downloaded when it is time.
///
/// It is in no lane and holds no lock while it builds. An update need not wait for it, and
/// looks at everything again.
pub async fn build_ahead(config: &Config, runner: &crate::process::Runner) -> Result<()> {
    let chosen = building::chosen(config)?;
    let power = building::power(runner).await;
    if !may_build(Wanted::ByItself, chosen, power) {
        return Ok(());
    }
    if fs::lock(&config.deployment_lock, false)?.is_none() {
        return Ok(());
    }
    let Ok(approval) = refusal(config) else {
        return Ok(());
    };
    let previous = pending::load(config).ok().flatten();
    let set = pending::compute(config, now(), previous.as_ref());
    let base = |it: &&PendingItem| it.kind == "input" || it.kind == "package";
    let items: Vec<_> = set.items.iter().filter(base).collect();
    let ahead = config.state_directory.join(AHEAD);
    fs::private_directory(&ahead)?;
    for old in std::fs::read_dir(&ahead)? {
        let old = old?;
        if items.is_empty() || old.file_name() != *set.id {
            std::fs::remove_dir_all(old.path())?;
        }
    }
    let directory = ahead.join(&set.id);
    if items.is_empty() || directory.exists() {
        return Ok(());
    }
    fs::private_directory(&directory)?;
    // Never saved: whoever watches the lanes sees no job.
    let mut status = Status::new(directory.join("status"), &Job::CheckOnly)?;
    let system = System {
        config,
        runner,
        status: &mut status,
    };
    let built = async {
        let prepared = prepare(&system, &approval, &items, now()).await?;
        build(&system, &prepared.stage, &directory).await
    };
    let built = built.await;
    if runner.check_cancelled().is_err() {
        // It was stopped and has not failed.
        std::fs::remove_dir_all(&directory)?;
    }
    built.map(drop)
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
        let text = "A rebuild or update is running; reboot when it finishes";
        return Err(say(NotStarted::Running, text));
    };
    if recovery_pending(config) {
        let text = "An interrupted deployment needs recovery before reboot";
        return Err(say(NotStarted::Blocked(WhyNot::NeedsRecovery), text));
    }
    let active =
        std::fs::canonicalize(&config.active_system).context("Active system unreadable")?;
    let profile =
        std::fs::canonicalize(&config.system_profile).context("System profile unreadable")?;
    if active != profile {
        let text = "The active system is not the next boot target";
        return Err(say(NotStarted::Blocked(WhyNot::OtherNextBoot), text));
    }
    let booted = std::fs::canonicalize("/run/booted-system").context("Booted system unreadable")?;
    if !crate::generations::restart(&active, &booted).needed {
        let text = "The active system does not need a reboot";
        return Err(say(NotStarted::RebootNotNeeded, text));
    }
    runner
        .run(
            "systemctl",
            &["--no-block", "--check-inhibitors=yes", "reboot"],
        )
        .await
        .map_err(|error| say(NotStarted::NotTaken, format!("{error:#}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Attempt, AttemptOutcome, AttemptStep, Blocker, PendingItem, PendingSet, failed_derivation,
        identity, named, plans,
    };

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
            outcome: AttemptOutcome::Failed,
            step: AttemptStep::Build,
            changed: false,
            error: None,
            blocker: Some(Blocker {
                item: Some("input:nixpkgs".into()),
                name: None,
                derivation: None,
                lock: None,
                reason: "it does not build".into(),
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
            outcome: AttemptOutcome::Refused,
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
