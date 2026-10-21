//! Independent vendor updates: no Git, host flake, or local project dependency.
pub mod discovery;
pub mod failure;
mod model;
pub mod profiles;
pub use model::{
    Asset, Hold, Operation, Release, Tool, ToolPhase, ToolState, VendorConfig, Version,
};

use crate::{
    config::Config,
    fs::{lock, private_directory, read_json, remove, write_json},
    job::{Outcome, Phase, Status, now},
    process::{Interruption, Runner},
};
use anyhow::{Context, Result, ensure};
use discovery::Metadata;
use profiles::Profiles;
use std::{collections::BTreeMap, os::unix::fs::FileTypeExt};

async fn update(
    profiles: &Profiles<'_>,
    client: &impl Metadata,
    tool: Tool,
    check_only: bool,
) -> Result<bool> {
    profiles.initialize(tool)?;
    let Some(_held) = lock(&profiles.directory(tool).join("update.lock"), true)? else {
        return Ok(false);
    };
    profiles.prune(tool)?;
    let mut state = profiles.status(tool)?;
    state.phase = ToolPhase::Checking;
    state.last_attempt = Some(now());
    state.error = None;
    profiles.save(&state)?;
    let result = update_inner(profiles, client, &mut state, check_only).await;
    let success = match result {
        Ok(success) => success,
        Err(error) => {
            eprintln!("{tool}: {error:#}");
            state.fail(error);
            false
        }
    };
    // Every early return, including held/check-only/current, finalizes status.
    state.finished_at = Some(now());
    profiles.save(&state)?;
    Ok(success)
}
async fn update_inner(
    profiles: &Profiles<'_>,
    client: &impl Metadata,
    state: &mut ToolState,
    check_only: bool,
) -> Result<bool> {
    let tool = state.tool;
    let release = discovery::discover(client, tool).await?;
    state.latest_version = Some(release.version.clone());
    state.latest_release = Some(release);
    state.last_successful_check = Some(now());
    profiles.save(state)?;
    if state.hold.is_some() {
        state.phase = ToolPhase::Held;
        state.error = Some(format!(
            "Updates paused after rollback; use ai-tools resume {tool}"
        ));
        return Ok(false);
    }
    let release = state
        .latest_release
        .as_ref()
        .context("missing discovered release")?;
    if let Some(installed) = &state.installed_version {
        ensure!(
            release.version.parse::<Version>()? >= installed.parse()?,
            "vendor latest moved backwards; refusing an automatic downgrade"
        );
    }
    let current = profiles.installed(tool)?.as_ref() == Some(release);
    let fingerprint = release.fingerprint(&profiles.config.vendor)?;
    let current = current && profiles.current_fingerprint(tool)?.as_deref() == Some(&fingerprint);
    if let Some(failure) = &state.build_failure
        && failure.fingerprint == fingerprint
        && (check_only || failure.blocked(&fingerprint, now()))
    {
        state.phase = ToolPhase::Failed;
        state.error = Some(format!(
            "{}\nBuild suppressed: {}; use ai-tools retry {tool}",
            failure.error,
            failure
                .retry_at
                .map_or("unchanged failed inputs".into(), |at| format!(
                    "retry after {at}"
                ))
        ));
        return Ok(false);
    }
    if check_only {
        state.phase = if current {
            ToolPhase::Current
        } else {
            ToolPhase::Available
        };
        return Ok(true);
    }
    if current {
        state.phase = ToolPhase::Current;
        return Ok(true);
    }
    state.phase = ToolPhase::Building;
    profiles.save(state)?;
    let profile = match profiles.build(release, &fingerprint).await {
        Ok(profile) => profile,
        Err(error) => {
            // Cancellation is not evidence that these immutable inputs are bad.
            if !profiles
                .runner
                .cancelled
                .load(std::sync::atomic::Ordering::SeqCst)
                && error.downcast_ref::<Interruption>() != Some(&Interruption::Cancelled)
            {
                state.build_failure = Some(failure::BuildFailure::record(
                    state.build_failure.as_ref(),
                    fingerprint,
                    &error,
                    now(),
                ));
            }
            return Err(error);
        }
    };
    state.build_failure = None;
    profiles.runner.check_cancelled()?;
    profiles.activate(tool, &profile)?;
    state.phase = ToolPhase::Activated;
    state.last_activation = Some(now());
    Ok(true)
}
fn incident_keys(states: &[ToolState]) -> Vec<String> {
    states
        .iter()
        .filter(|s| s.problem().is_some())
        .map(|state| {
            if let Some(failure) = &state.build_failure {
                format!("{}:build:{}", state.tool, failure.fingerprint)
            } else if let Some(hold) = &state.hold {
                format!("{}:hold:{}", state.tool, hold.since)
            } else if state.phase == ToolPhase::Failed {
                format!(
                    "{}:failure:{}",
                    state.tool,
                    state
                        .error
                        .as_deref()
                        .and_then(|error| error.lines().next())
                        .unwrap_or("unknown")
                        .chars()
                        .take(256)
                        .collect::<String>()
                )
            } else {
                format!("{}:stale", state.tool)
            }
        })
        .collect()
}
fn reconcile_incidents(previous: Vec<String>, active: &[String]) -> (Vec<String>, bool) {
    let seen: Vec<_> = previous
        .into_iter()
        .filter(|key| active.contains(key))
        .collect();
    let fresh = active.iter().any(|key| !seen.contains(key));
    (seen, fresh)
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct NotificationState {
    at: Option<u64>,
    incidents: Vec<String>,
}
impl NotificationState {
    fn reconcile(&mut self, active: &[String], now: u64, interval: u64) -> bool {
        let (seen, fresh) = reconcile_incidents(std::mem::take(&mut self.incidents), active);
        self.incidents = seen;
        // Retain the last successful delivery time even while recovering or
        // throttled. Pending incidents are acknowledged only after delivery.
        fresh && self.at.is_none_or(|at| now.saturating_sub(at) >= interval)
    }
    fn delivered(&mut self, active: Vec<String>, now: u64) {
        self.at = Some(now);
        self.incidents = active;
    }
}
async fn notify(profiles: &Profiles<'_>, message: Option<&str>) -> Result<()> {
    let marker = profiles.root().join("last-notification.json");
    let mut last: NotificationState = read_json(&marker)?.unwrap_or_default();
    let active = incident_keys(&reports(profiles.config));
    let due = last.reconcile(&active, now(), profiles.config.notify_interval);
    private_directory(&profiles.config.ai_state_directory)?;
    private_directory(&profiles.root())?;
    // Clear recovered incidents even without a desktop session. Never acknowledge
    // a new incident until delivery succeeds.
    write_json(&marker, &last, 0o644)?;
    if !due || message.is_none() {
        return Ok(());
    }
    let message = message.unwrap_or_default();
    let user = nix::unistd::User::from_name(&profiles.config.username)?
        .context("notification user missing")?;
    let bus = std::path::PathBuf::from(format!("/run/user/{}/bus", user.uid));
    if !std::fs::metadata(&bus).is_ok_and(|m| m.file_type().is_socket()) {
        return Ok(());
    }
    let mut runner = profiles.runner.clone();
    runner.timeout = std::time::Duration::from_secs(15);
    runner
        .run(
            "runuser",
            &[
                "-u",
                &profiles.config.username,
                "--",
                "env",
                &format!("DBUS_SESSION_BUS_ADDRESS=unix:path={}", bus.display()),
                "notify-send",
                "--urgency=critical",
                "--app-name=nixos-ai-tools",
                "AI tool updates need attention",
                &message.chars().take(1500).collect::<String>(),
            ],
        )
        .await?;
    last.delivered(active, now());
    write_json(&marker, &last, 0o644)
}
/// The caller holds the AI family lock. Per-tool outcomes never mutate shared
/// status from concurrent futures; ordinary failures do not cancel other tools.
pub async fn batch(
    config: &Config,
    runner: &Runner,
    status: &mut Status,
    operation: &Operation,
    client: Option<&impl Metadata>,
) -> Result<Outcome> {
    ensure!(
        matches!(operation, Operation::Update(..) | Operation::Stale),
        "not a vendor batch operation"
    );
    let profiles = Profiles { config, runner };
    let before = reports(config);
    status.phase(Phase::Checking)?;
    let results = if let Operation::Update(tools, check_only) = operation {
        let client = client.context("missing metadata client")?;
        futures_util::future::join_all(tools.iter().map(|&tool| {
            let profiles = &profiles;
            async move { (tool, update(profiles, client, tool, *check_only).await) }
        }))
        .await
        .into_iter()
        .collect::<BTreeMap<_, _>>()
    } else {
        BTreeMap::new()
    };
    let (phase, outcome) = summarize(config, &results, matches!(operation, Operation::Stale));
    status.components = reports(config)
        .into_iter()
        .map(|mut state| {
            if let Some(Err(error)) = results.get(&state.tool) {
                state.fail(error);
            }
            let old = before.iter().find(|old| old.tool == state.tool);
            let changed = matches!(operation, Operation::Update(_, false))
                && state.phase == ToolPhase::Activated
                && old.is_some_and(|old| {
                    old.installed_version != state.installed_version
                        || old.profile != state.profile
                        || old.last_activation != state.last_activation
                });
            let incident = incident_keys(std::slice::from_ref(&state))
                .into_iter()
                .next();
            shelllist_update_status::ComponentResult {
                name: state.tool.to_string(),
                before: old.and_then(|old| old.installed_version.clone()),
                after: state.installed_version.clone(),
                changed,
                phase: serde_json::to_value(state.phase)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                error: state
                    .problem()
                    .map(|message| message.chars().take(1200).collect()),
                incident,
            }
        })
        .collect();
    status.phase(phase)?;
    if config.notification_owner == shelllist_update_status::NotificationOwner::Legacy
        && let Err(notification) = notify(&profiles, outcome.error.as_deref()).await
    {
        eprintln!("Desktop notification unavailable: {notification:#}");
    }
    Ok(outcome)
}

fn summarize(
    config: &Config,
    results: &BTreeMap<Tool, Result<bool>>,
    stale: bool,
) -> (Phase, Outcome) {
    let succeeded = results.values().all(|result| matches!(result, Ok(true)));
    let mut states = reports(config);
    for state in &mut states {
        if let Some(Err(error)) = results.get(&state.tool) {
            state.fail(error);
        }
    }
    let mut problems: Vec<_> = states.iter().filter_map(ToolState::problem).collect();
    if !succeeded && problems.is_empty() {
        problems.push("A tool is busy; retry after its current operation finishes".into());
    }
    // First matching row wins; availability outranks a previous activation.
    let phase = [
        (
            !problems.is_empty(),
            if stale { Phase::Stale } else { Phase::Blocked },
        ),
        (
            states.iter().any(|s| s.phase == ToolPhase::Available),
            Phase::Available,
        ),
        (
            states.iter().any(|s| s.phase == ToolPhase::Activated),
            Phase::Activated,
        ),
    ]
    .into_iter()
    .find(|(applies, _)| *applies)
    .map_or(Phase::Current, |(_, phase)| phase);
    let error =
        (!problems.is_empty()).then(|| problems.join("; ").chars().take(6000).collect::<String>());
    (
        phase,
        Outcome {
            exit_code: i32::from(!succeeded),
            status_code: i32::from(!stale && error.is_some()),
            error,
        },
    )
}
pub fn control(config: &Config, operation: &Operation) -> Result<()> {
    let runner = Runner::new(config.runtime_path.as_str());
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    let (tool, rollback) = match operation {
        Operation::Rollback(tool) => (*tool, true),
        Operation::Resume(tool) | Operation::Retry(tool) => (*tool, false),
        _ => anyhow::bail!("not a tool control operation"),
    };
    profiles.initialize(tool)?;
    let _held = lock(&profiles.directory(tool).join("update.lock"), true)?
        .context("tool update is busy")?;
    if matches!(operation, Operation::Retry(_)) {
        let mut state = profiles.status(tool)?;
        ensure!(
            state.hold.is_none(),
            "{tool} is held after rollback; use resume first"
        );
        state.build_failure = None;
        profiles.save(&state)
    } else if rollback {
        profiles.rollback(tool)
    } else {
        remove(&profiles.directory(tool).join("hold.json"))
    }
}
pub fn reports(config: &Config) -> Vec<ToolState> {
    let runner = Runner::new(config.runtime_path.as_str());
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    Tool::ALL
        .into_iter()
        .map(|tool| profiles.report(tool))
        .collect()
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    #[test]
    fn failure_keys_ignore_diagnostic_bodies_but_preserve_distinct_summaries() {
        let mut state = ToolState::empty(Tool::T3);
        state.fail("command nix-build exited with status 1\n/tmp/first: timing 1ms");
        let first = incident_keys(&[state.clone()]);
        state.fail("command nix-build exited with status 1\n/tmp/second: timing 9ms");
        assert_eq!(incident_keys(&[state.clone()]), first);
        state.fail("release metadata is invalid\nnew details");
        assert_ne!(incident_keys(&[state]), first);
    }
    #[test]
    fn throttling_preserves_delivery_time_and_never_acknowledges_pending_incidents() {
        let first = vec!["t3:failure:first".into()];
        let next = vec!["pi:failure:second".into()];
        let mut state = NotificationState::default();
        assert!(state.reconcile(&first, 100, 60));
        // No session or failed delivery: the next run must still attempt it.
        assert!(state.reconcile(&first, 101, 60));
        assert!(state.at.is_none() && state.incidents.is_empty());
        state.delivered(first.clone(), 101);
        assert!(!state.reconcile(&first, 500, 60));
        assert!(!state.reconcile(&next, 120, 60));
        assert_eq!(state.at, Some(101));
        assert!(state.incidents.is_empty());
        // Persist/reload while throttled; the deadline must survive that write.
        let mut state: NotificationState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(!state.reconcile(&next, 160, 60));
        assert!(state.reconcile(&next, 161, 60));
        state.delivered(next.clone(), 161);
        assert!(!state.reconcile(&[], 170, 60));
        assert!(state.incidents.is_empty());
        assert!(!state.reconcile(&next, 180, 60));
        assert!(state.reconcile(&next, 221, 60));
        let mut legacy: NotificationState = serde_json::from_str(r#"{"at":10}"#).unwrap();
        assert!(!legacy.reconcile(&first, 20, 60));
        assert!(legacy.reconcile(&first, 70, 60));
    }
    #[test]
    fn incidents_alert_once_recover_independently_and_realert_on_recurrence() {
        let first = vec!["t3:build:a".into()];
        let (seen, fresh) = reconcile_incidents(Vec::new(), &first);
        assert!(fresh && seen.is_empty()); // no delivery yet: don't acknowledge
        let (seen, fresh) = reconcile_incidents(first.clone(), &first);
        assert!(!fresh && seen == first);
        let next = vec!["t3:build:a".into(), "pi:build:b".into()];
        assert!(reconcile_incidents(first.clone(), &next).1);
        let (seen, fresh) = reconcile_incidents(next, &first);
        assert!(!fresh && seen == first);
        let (seen, fresh) = reconcile_incidents(seen, &[]);
        assert!(!fresh && seen.is_empty());
        assert!(reconcile_incidents(seen, &first).1);
    }
}
